import SwiftUI
import UniformTypeIdentifiers

struct HomeView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.horizontalSizeClass) private var width
    @Environment(\.verticalSizeClass) private var height
    // Above the switch, so a fold keeps them; a launch or an unlock starts on Items as ever.
    @State private var tab = PhoneTab.items
    @State private var watchPath: [ItemRef] = []

    /// Sidebar and columns wherever the window is regular both ways (iPad, iPhone Duo's inner display, the Mac),
    /// tabs otherwise: size classes, never the device, so folding a Duo or resizing an iPad window switches live.
    /// A phone turned sideways (regular width on the big ones, compact height) keeps its tabs.
    private var split: Bool { width != .compact && height != .compact }

    /// An earlier version stays open only while the phone's tab in view shows its item (the Items tab follows the
    /// selection, Watchtower its own stack): otherwise it would come back in the other stack, or after a fold.
    private func keepVersion() {
        guard !split, let v = model.openVersion else { return }
        let shown = switch tab {
        case .items: v.ref.id == model.selection
        case .watchtower: watchPath.last == v.ref
        default: false
        }
        if !shown { model.openVersion = nil }
    }

    /// An item list, not one of the sidebar's pages.
    private var listed: Bool { model.navIsList || model.nav == .trash }

    /// For an approval's notification, once no sheet would lose its work or what it shows only once (`staysOpen`).
    private func openInbox() {
        guard model.showInbox, model.holding.isEmpty else { return }
        model.showInbox = false
        if split { model.nav = .inbox } else { tab = .inbox }
    }

    var body: some View {
        Group {
            if split {
                SplitHome()
            } else {
                PhoneHome(tab: $tab, watchPath: $watchPath)
            }
        }
        .environment(\.split, split)
        // Folding or unfolding keeps the place: the sidebar's Watchtower, Inbox or Settings is that tab and back, the open
        // item stays open (the phone's Items stack follows model.selection; one opened from Watchtower is selected under All
        // items, as the columns' Watchtower does), and the editor's sheet hangs above the switch.
        .onChanged(of: split) { _, split in
            // Several picked with ⌘-click, then narrowed into one page: they stay picked, in *Select*.
            if !split, model.picked.count > 1 { model.selecting = true }
            if split {
                switch tab {
                case .settings where model.accountPage != nil:
                    model.nav = model.accountPage
                    model.accountPage = nil
                case .watchtower:
                    if let r = watchPath.last { model.nav = .all; model.selection = r.id } else { model.nav = .watchtower }
                case .inbox: model.nav = .inbox
                case .settings: model.nav = .settings
                default: break
                }
                watchPath = []
            } else {
                switch model.nav {
                case .watchtower?: tab = .watchtower; model.nav = .all
                case .inbox?: tab = .inbox; model.nav = .all
                case .settings?, .agents?, .vaults?: tab = .settings; model.nav = .all
                case .account?, .people?: model.accountPage = model.nav; model.nav = .all
                default: tab = .items
                }
            }
        }
        .onChanged(of: tab) { _, now in
            keepVersion()
            // Left with its tab, so the vault menu opens it again.
            if now != .settings { model.accountPage = nil }
            model.rateTurn = 0
        }
        .onChanged(of: watchPath) { _, _ in
            keepVersion()
            model.rateTurn = 0
        }
        // An approval's notification was tapped (perhaps before the unlock that shows this).
        .onChanged(of: model.showInbox, initial: true) { _, _ in openInbox() }
        // An account's settings or People, from the phone's vault menu.
        .onChanged(of: model.accountPage) { _, p in if p != nil { tab = .settings } }
        // An item link was opened, perhaps before the unlock that shows this, or over an open editor.
        .onChanged(of: model.itemLink, initial: true) { _, _ in model.followLink() }
        .onChanged(of: model.editor == nil) { _, _ in model.followLink() }
        .onChanged(of: model.holding.isEmpty) { _, _ in
            openInbox()
            model.followLink()
        }
        // Folded while it was locked: the phone's Items has lists only.
        .onAppear { if !split, !listed, model.holding.isEmpty { model.nav = .all } }
        // ⌘F where there's no item search: it's spent, so the next one counts.
        .onChanged(of: model.focusSearch) { _, f in if f, !listed || (!split && tab != .items) { model.focusSearch = false } }
        .onChanged(of: model.showItems) { _, go in
            guard go else { return }
            model.showItems = false
            tab = .items
        }
        // *Show in Watchtower* on an item's page; `WatchtowerView` scrolls to the list.
        .onChanged(of: model.watchList) { _, f in
            guard f != nil else { return }
            if split { model.nav = .watchtower } else { (tab, watchPath) = (.watchtower, []) }
        }
        .sheet(item: model.binding(\.editor)) { req in
            Group { if let link = req.code { CodePicker(link: link) } else { ItemEditor(request: req) } }
                #if os(macOS)
                .frame(minWidth: 560, minHeight: 640)
                #endif
        }
        .sheet(item: Binding(reading: { model.moving.flatMap { $0.shown ? $0 : nil } }, set: { if $0 == nil { model.closeMoving() } })) { MovingSheet(m: $0) }
        .modifier(TagDialogs())
    }
}

extension View {
    /// What a link in the sidebar's page (Settings, Vaults and sharing, Agents, an account's) opens beside it: the iPad
    /// would keep it there, over the item, when another row of the sidebar is tapped.
    @ViewBuilder func leavesWithPage() -> some View {
        #if os(iOS)
        modifier(LeavesWithPage())
        #else
        self
        #endif
    }

    /// A sheet that can't be swiped away while `on`: work is running in it, or it shows something once. An item link or
    /// an approval's notification opened from then on waits until it closes, since the work's error shows in it too.
    func staysOpen(_ on: Bool) -> some View { interactiveDismissDisabled(on).holdsLinks(on) }

    /// A sheet an item link waits for, from the first time it's `on` until it closes.
    func holdsLinks(_ on: Bool = true) -> some View { modifier(HoldsLinks(on: on)) }

    /// A page an item link waits for only while `on`: work is running in it, and it stays open after.
    func holdsLinks(while on: Bool) -> some View { modifier(HoldsLinks(on: on, untilClosed: false)) }
}

#if os(iOS)
/// What a page's link opened, for the sidebar to close: with another page open over it, it's told of no change itself.
@MainActor
final class OpenedPage: ObservableObject {
    var close: DismissAction?
}

/// Those of one window's columns, each as long as it's open.
@MainActor
final class OpenedPages {
    let all = NSHashTable<OpenedPage>.weakObjects()

    func close() { for page in all.allObjects { page.close?() } }
}

private extension EnvironmentValues {
    @Entry var openedPages: OpenedPages?
}

private struct LeavesWithPage: ViewModifier {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openedPages) private var pages
    @StateObject private var page = OpenedPage()

    func body(content: Content) -> some View {
        content.onAppear {
            page.close = dismiss
            pages?.all.add(page)
        }
    }
}
#endif

private struct HoldsLinks: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Environment(\.settingsWindow) private var settingsWindow
    let on: Bool
    var untilClosed = true
    @State private var id = UUID()

    func body(content: Content) -> some View {
        content
            .onChanged(of: on, initial: true) { _, on in if on, !settingsWindow { model.holding.insert(id) } else if !untilClosed { model.holding.remove(id) } }
            .onDisappear { model.holding.remove(id) }
    }
}

/// *Rename tag…* and *Remove tag…* (UI.md "Desktop sidebar"): every item with the tag, in every vault you can edit.
private struct TagDialogs: ViewModifier {
    @EnvironmentObject var model: AppModel

    private func asked(_ rename: Bool) -> Binding<Bool> {
        Binding(get: {
            switch model.tagAsk { case .rename?: return rename; case .remove?: return !rename; case nil: return false }
        }, set: { if !$0 { model.tagAsk = nil } })
    }

    func body(content: Content) -> some View {
        content
            .alert(t("Rename tag"), isPresented: asked(true), presenting: model.tagAsk) { ask in
                TextField(t("Name"), text: model.binding(\.tagDraft)).plainInput()
                Button(t("Cancel"), role: .cancel) {}
                Button(t("Rename")) { model.retag(ask.tag, to: model.tagDraft) }
                    .disabled(model.tagDraft.trimmingCharacters(in: .whitespaces).isEmpty || model.tagDraft.trimmingCharacters(in: .whitespaces) == ask.tag)
            }
            .alert(t("Remove the tag “{tag}”?", ["tag": model.tagAsk?.tag ?? ""]), isPresented: asked(false), presenting: model.tagAsk) { ask in
                Button(t("Cancel"), role: .cancel) {}
                Button(t("Remove tag"), role: .destructive) { model.retag(ask.tag, to: nil) }
            } message: { _ in
                Text(t("It comes off every item that has it. Each item keeps its earlier version in its history."))
            }
    }
}

/// A tag's *Rename tag…* and *Remove tag…*: the sidebar row's menu, and the menu over a tag's list.
struct TagMenuItems: View {
    @EnvironmentObject var model: AppModel
    let tag: String

    var body: some View {
        Button { model.tagDraft = tag; model.tagAsk = .rename(tag) } label: { Label(t("Rename tag…"), systemImage: "pencil") }
        Button(role: .destructive) { model.tagAsk = .remove(tag) } label: { Label(t("Remove tag…"), systemImage: "tag.slash") }
    }
}

// MARK: Phone

enum PhoneTab: String { case items, watchtower, inbox, settings }

struct PhoneHome: View {
    @EnvironmentObject var model: AppModel
    @Binding var tab: PhoneTab
    @Binding var watchPath: [ItemRef]

    var body: some View {
        TabView(selection: $tab) {
            // The open item is the selection, as in the columns, so it stays open across a fold.
            NavigationStack(path: Binding(reading: { model.summary(model.selection).map { [$0.ref] } ?? [] }, set: { model.selection = $0.last?.id })) {
                ItemList()
                    .navigationDestination(for: ItemRef.self) { ItemDetail(ref: $0) }
            }
            .tabItem { Label("Items", systemImage: "key.horizontal") }
            .tag(PhoneTab.items)
            #if os(iOS)
            // Selecting: the bar under the list takes its place.
            .toolbar(model.selecting ? .hidden : .automatic, for: .tabBar)
            #endif
            NavigationStack(path: $watchPath) {
                WatchtowerView()
                    .navigationDestination(for: ItemRef.self) { ItemDetail(ref: $0) }
            }
            .tabItem { Label("Watchtower", systemImage: "binoculars") }
            .badge(model.watch.count)
            .tag(PhoneTab.watchtower)
            NavigationStack { InboxView() }
                .tabItem { Label("Inbox", systemImage: "tray") }
                .badge(model.inboxCount)
                .tag(PhoneTab.inbox)
            NavigationStack {
                SettingsView()
                    .navigationDestination(isPresented: Binding(get: { model.accountPage != nil }, set: { if !$0 { model.accountPage = nil } })) { AccountPage(nav: model.accountPage) }
            }
                .tabItem { Label("Settings", systemImage: "gearshape") }
                .tag(PhoneTab.settings)
        }
        .onAppear { model.listHidden = tab != .items }
        .onChanged(of: tab) { _, now in model.listHidden = now != .items }
        .onDisappear { model.listHidden = false }
    }
}

/// The phone's vault picker: All vaults, Favorites, then each account over its vaults, *New vault* and *People*.
struct VaultMenu: View {
    @EnvironmentObject var model: AppModel
    @State private var creating: String?

    var body: some View {
        Menu {
            Picker("Show", selection: model.binding(\.nav)) {
                Label("All items", systemImage: "square.stack").tag(Nav?.some(.all))
                Label("Favorites", systemImage: "star").tag(Nav?.some(.favorites))
                if model.hasPlaces { Label("Nearby", systemImage: "location").tag(Nav?.some(.nearby)) }
            }
            if !model.kinds.isEmpty {
                Menu {
                    Picker("Categories", selection: model.binding(\.nav)) {
                        ForEach(model.kinds, id: \.name) { k in
                            Label { Text(kindPlural(k.name)); Text(verbatim: "\(k.n)") } icon: { Image(systemName: kindIcon(k.name, k.icon)) }.tag(Nav?.some(.kind(k.name)))
                        }
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                } label: {
                    Label("Categories", systemImage: "square.grid.2x2")
                }
            }
            ForEach(model.known) { k in
                let open = model.account(k.id) != nil
                Section {
                    // The account opens its settings, where a locked one unlocks.
                    Button { model.accountPage = .account(k.id) } label: {
                        Text(verbatim: k.username)
                        Text(verbatim: open ? k.host : k.host + " · " + t("Locked"))
                        Image(systemName: "gearshape")
                    }
                    .accessibilityHint(t("Account settings"))
                    if open { rows(k) } else { Button { model.accountPage = .account(k.id) } label: { Label("Unlock", systemImage: "lock.open") }.accessibilityLabel(model.named(t("Unlock"), k)) }
                }
            }
            if !model.tagCounts.isEmpty {
                Menu {
                    Picker("Tags", selection: model.binding(\.nav)) {
                        ForEach(model.tagCounts, id: \.name) { tag in
                            Label { Text(verbatim: tag.name); Text(verbatim: "\(tag.n)") } icon: { Image(systemName: "tag") }.tag(Nav?.some(.tag(tag.name)))
                        }
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                } label: {
                    Label("Tags", systemImage: "tag")
                }
            }
            Section {
                Picker("More", selection: model.binding(\.nav)) {
                    Label("Archive", systemImage: "archivebox").tag(Nav?.some(.archive))
                    Label("Recently Deleted", systemImage: "trash").tag(Nav?.some(.trash))
                }
            }
        } label: {
            HStack(spacing: 4) {
                Text(title).font(.headline)
                Image(systemName: "chevron.down").font(.caption.weight(.semibold))
            }
            .foregroundStyle(Palette.fg)
        }
        .accessibilityLabel(t("Vault: {name}", ["name": title]))
        .modifier(NewVaultDialog(account: $creating) { model.nav = .vault(account: $0, id: $1) })
    }

    /// An open account's vaults, then *New vault* and *People*.
    @ViewBuilder
    private func rows(_ k: KnownAccount) -> some View {
        // Not a Picker, which a menu draws apart from what's around it.
        ForEach(model.vaults.filter { $0.accountId == k.id }, id: \.key) { v in
            let nav = Nav.vault(account: v.accountId, id: v.id)
            Toggle(isOn: Binding(get: { model.nav == nav }, set: { _ in model.nav = nav })) {
                Label(vaultName(v.name), systemImage: v.members.count > 1 ? "person.2" : "lock")
            }
        }
        Button { creating = k.id } label: { Label("New vault", systemImage: "plus") }.accessibilityLabel(model.named(t("New vault"), k))
        Button { model.accountPage = .people(k.id) } label: { Label("People", systemImage: "person.2") }.accessibilityLabel(model.named(t("People"), k))
    }

    var title: String { model.navTitle }
}

// MARK: Mac and iPad

struct SplitHome: View {
    @EnvironmentObject var model: AppModel
    @State var columns = NavigationSplitViewVisibility.all
    #if os(macOS)
    @AppStorage(DesktopPrefs.listWidth) private var savedWidth: Double = 0
    @State private var importing = false
    #else
    @State private var pages = OpenedPages()
    @State private var width: CGFloat = 0
    @State private var tucked = false
    #endif

    var body: some View {
        #if os(macOS)
        GeometryReader { g in desktop(g.size.width) }
            .sheet(isPresented: $importing) { ImportView(shown: model.vaultInView) }
            // One item always selected while list and item show side by side (UI.md "Desktop selection").
            .onAppear { select(searched: false) }
            .onChanged(of: model.items.map(\.key)) { _, _ in select(searched: false) }
            // Several picked no more (another list, Escape, a batch done): one item again.
            .onChanged(of: model.picked.isEmpty) { _, e in if e { select(searched: false) } }
            .onChanged(of: model.query) { _, q in select(searched: !q.isEmpty) }
            .onChanged(of: model.selection) { _, s in
                if let s { UserDefaults.standard.set(s, forKey: DesktopPrefs.lastSelection) }
                // Nothing, or an item this list doesn't show: one it shows instead.
                if s == nil || (listsItems && !model.items.contains { $0.key == s }) { select(searched: false) }
            }
            .onChanged(of: model.focusSearch) { _, f in
                guard f else { return }
                // ⌘F over an empty list: the list and its search come back.
                if spans { model.searchHeld = true }
            }
            // Only the list's own divider, dragged by hand (UI.md "List width"): not the sidebar's, nor a window
            // resized or laid out (AppKit names the divider for those too), so the mouse is down and it's no resize.
            .onReceive(NotificationCenter.default.publisher(for: NSSplitView.didResizeSubviewsNotification)) { n in
                guard let split = n.object as? NSSplitView, split.subviews.count == 3, n.userInfo?["NSSplitViewDividerIndex"] as? Int == 1,
                      NSApp.currentEvent?.type == .leftMouseDragged, let w = split.window, w === NSApp.keyWindow, !w.inLiveResize,
                      listsItems || model.nav == .watchtower else { return }
                savedWidth = split.subviews[1].frame.width.rounded()
            }
        #else
        NavigationSplitView(columnVisibility: $columns) {
            Sidebar {
                model.nav = .settings
                // In view at once, where the sidebar lies over it (an 11-inch iPad in portrait, a Duo).
                // ponytail: no API says which it is; iOS 27 has room for the three from 1032 points (13-inch), not at 951.
                if width < 1000 { (columns, tucked) = (.doubleColumn, true) }
            }
                .navigationSplitViewColumnWidth(min: 200, ideal: 230)
        } content: {
            content
                .navigationSplitViewColumnWidth(min: 280, ideal: 340)
        } detail: {
            NavigationStack {
                if model.picked.count > 1 || model.selecting {
                    ManySelected()
                } else if let s = model.summary(model.selection) {
                    ItemDetail(ref: s.ref).id(s.key)
                } else {
                    VStack(spacing: 12) {
                        Wordmark(size: 28).opacity(0.5)
                        Text(model.items.isEmpty ? " " : t("Select an item")).foregroundStyle(Palette.muted)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Palette.bg)
                }
            }
        }
        .environment(\.openedPages, pages)
        .background(GeometryReader { g in Color.clear.onChanged(of: g.size.width, initial: true) { _, w in
            width = w
            // Turned or widened: room for the sidebar the gear hid.
            if tucked, w >= 1000 { (columns, tucked) = (.all, false) }
        } })
        .onChanged(of: model.nav) { _, _ in pages.close() }
        // Unfolded with an item open: the list and the item, not the sidebar over them (it's a tap away).
        .onAppear { if model.selection != nil { columns = .doubleColumn } }
        #endif
    }

    @ViewBuilder
    private var content: some View {
        switch model.nav ?? .all {
        case .watchtower: WatchtowerView()
        case .inbox: InboxView()
        case .agents: AgentsView()
        case .vaults: VaultsView()
        case .account, .people: AccountPage(nav: model.nav)
        case .settings: SettingsView()
        default: ItemList()
        }
    }

    #if os(macOS)
    /// An item list (not Watchtower, Inbox, Agents, Vaults and sharing or an account's page).
    private var listsItems: Bool {
        switch model.nav ?? .all {
        case .watchtower, .inbox, .agents, .vaults, .account, .people, .settings: return false
        default: return true
        }
    }

    /// An empty list, with no search, takes the list's and the item's place (UI.md "No empty item pane"). Not while
    /// the search has the keyboard: that stays until Escape or another list.
    private var spans: Bool { listsItems && model.items.isEmpty && model.query.isEmpty && !model.searchHeld }

    private func select(searched: Bool) {
        // Not while several are picked: none is open then (UI.md "Selecting many").
        guard listsItems, !model.locked, model.picked.count < 2 else { return }
        let keys = model.shownKeys
        let pick = Desktop.pick(current: model.selection, last: UserDefaults.standard.string(forKey: DesktopPrefs.lastSelection), keys: keys, searched: searched)
        // Nothing selected only while the list shows nothing (a search that found nothing, an empty list).
        if pick != model.selection { model.selection = pick }
    }

    @ViewBuilder
    private func desktop(_ window: CGFloat) -> some View {
        if spans {
            NavigationSplitView(columnVisibility: $columns) {
                Sidebar().navigationSplitViewColumnWidth(min: 200, ideal: 230)
            } detail: {
                EmptyItems(importing: $importing, span: true)
                    .modifier(VaultBar())
                    .navigationTitle(model.navTitle)
                    .modifier(ListToolbar(importing: $importing))
            }
        } else {
            NavigationSplitView(columnVisibility: $columns) {
                Sidebar().navigationSplitViewColumnWidth(min: 200, ideal: 230)
            } content: {
                // Dragged wider or narrower, the width is kept on this computer (UI.md "List width"); never dragged, a
                // quarter of the panes. The item keeps 360 of them.
                content
                    .navigationSplitViewColumnWidth(min: Desktop.listMin, ideal: Desktop.listWidth(saved: savedWidth, total: window - 230))
            } detail: {
                NavigationStack { detail }
                    .navigationSplitViewColumnWidth(min: Desktop.itemMin, ideal: max(Desktop.itemMin, window - 230 - Desktop.listWidth(saved: savedWidth, total: window - 230)))
            }
        }
    }

    /// The item pane is never empty: the selected item, else what the list's emptiness means.
    @ViewBuilder
    private var detail: some View {
        if listsItems && model.picked.count > 1 {
            ManySelected()
        // In an item list, only an item it shows; Watchtower, Inbox and the rest keep the one opened from them.
        } else if let s = listsItems ? model.items.first(where: { $0.key == model.selection }) : model.summary(model.selection) {
            ItemDetail(ref: s.ref)
        } else if listsItems && model.items.isEmpty && !model.query.isEmpty {
            NoMatch()
        } else if listsItems && model.items.isEmpty {
            EmptyItems(importing: $importing)
        } else if model.nav == .watchtower && model.watch.isEmpty
                    && !model.allItems.contains(where: { model.breached[$0.key] != nil }) {
            // Watchtower with nothing to fix says so beside it too.
            VStack(spacing: 14) {
                Image(systemName: "checkmark.shield").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
                // With the breach check on, its answer may still be on its way (the list says so): nothing found so far.
                let breach = UserDefaults.standard.bool(forKey: Prefs.breachCheck)
                Text(breach ? t("Nothing found so far") : t("Nothing to fix")).font(.title3.weight(.semibold))
                Text(breach
                    ? t("Items show up here as Watchtower finds something to fix.")
                    : t("No weak or reused passwords, and no logins missing two-factor. Turn on the breach check to look for breached passwords too."))
                    .multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 320)
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Palette.bg)
        } else {
            // Inbox, Agents, Vaults and sharing, before anything was opened: the wordmark, quietly.
            Wordmark(size: 28).opacity(0.5)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Palette.bg)
        }
    }
    #endif
}

#if os(macOS)
/// A search that found nothing, beside the list: says so, and in All items or a vault you can add to, offers a new
/// item with the search as its title.
struct NoMatch: View {
    @EnvironmentObject var model: AppModel

    private var offers: Bool {
        switch model.nav ?? .all {
        case .all: return true
        case .vault(let a, let v): return model.vault(account: a, id: v).flatMap(\.role).map { $0 != .reader } ?? false
        default: return false
        }
    }

    var body: some View {
        let q = model.query.trimmingCharacters(in: .whitespaces)
        VStack(spacing: 14) {
            Image(systemName: "magnifyingglass").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
            Text("No matches").font(.title3.weight(.semibold))
            Text(offers ? t("Nothing in this list matches “{query}”. New item starts one with that title.", ["query": q]) : t("Nothing in this list matches “{query}”.", ["query": q]))
                .multilineTextAlignment(.center)
                .foregroundStyle(Palette.muted)
                .frame(maxWidth: 320)
            if offers {
                Button(t("New item")) { model.newItem(title: q) }.buttonStyle(.borderedProminent)
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg)
    }
}
#endif

/// The list's header: *Import* and *New item* (UI.md "Keyboard-first"); on the Mac no Sync button, since sync runs by
/// itself and *Sync Now* (⌘R) is in the menu.
struct ListToolbar: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var importing: Bool
    @Environment(\.split) private var split

    func body(content: Content) -> some View {
        content.toolbar {
            #if os(iOS)
            if model.selecting {
                // Selecting on a touch screen (UI.md "Selecting many on a touch screen").
                ToolbarItem(placement: .principal) { Text(t("{n} items selected", n: model.picked.count)).font(.headline) }
                ToolbarItem(placement: .topBarLeading) { Button(t("Select All")) { model.selectAll(touch: true) } }
                ToolbarItem(placement: .topBarTrailing) {
                    Button { model.endSelection(keepOne: false) } label: { Image(systemName: "xmark") }.accessibilityLabel(t("Cancel"))
                }
            } else {
                if !split { ToolbarItem(placement: .principal) { VaultMenu() } }
                ToolbarItem(placement: .topBarLeading) { FeedbackButton() }
                if model.navIsList && !model.items.isEmpty {
                    ToolbarItem(placement: .topBarTrailing) { Button(t("Select")) { model.picked = []; model.selecting = true } }
                }
            }
            #else
            ToolbarItem(placement: .automatic) { FeedbackButton() }
            ToolbarItem(placement: .primaryAction) {
                Button { importing = true } label: { Image(systemName: "square.and.arrow.down") }
                    .help(importHelp)
                    .accessibilityLabel(importHelp)
                    .disabled(model.accounts.isEmpty)
            }
            #endif
            if case .tag(let tag)? = model.nav, !model.selecting {
                ToolbarItem(placement: .primaryAction) {
                    Menu { TagMenuItems(tag: tag) } label: { Image(systemName: "ellipsis.circle") }.accessibilityLabel(t("More actions"))
                }
            }
            if !model.selecting {
                ToolbarItem(placement: .primaryAction) {
                    Button { model.newItem() } label: { Image(systemName: "plus") }
                        .accessibilityLabel("New item")
                        #if os(macOS)
                        .help(t("New item"))
                        #endif
                        .disabled(model.accounts.isEmpty)
                }
            }
            #if os(iOS)
            if model.syncing || model.saving > 0 {
                ToolbarItem(placement: .status) { ProgressView().controlSize(.small) }
            }
            #endif
        }
    }

    /// *Import into Work…* in a vault you can write to.
    private var importHelp: String {
        if case .vault(let a, let v)? = model.nav, let vi = model.vault(account: a, id: v), let r = vi.role, r != .reader {
            return t("Import into {name}…", ["name": vaultName(vi.name)])
        }
        return t("Import…")
    }
}

struct Sidebar: View {
    @EnvironmentObject var model: AppModel
    /// Opens Settings on the iPad. (The Mac has a menu for it.)
    private let gear: () -> Void
    /// The vault a drag is over, which takes the items.
    @State private var target: String?
    @State private var creating: String?
    @AppStorage(Prefs.categoriesOpen) private var categoriesOpen = false
    @AppStorage(Prefs.tagsOpen) private var tagsOpen = true
    @AppStorage(Prefs.foldedAccounts) private var folded = AccountIds()
    #if os(macOS)
    @Environment(\.layoutDirection) private var direction
    #endif

    init(gear: @escaping () -> Void = {}) { self.gear = gear }

    private func counted(_ name: String, icon: String, _ n: Int) -> some View {
        Label {
            HStack {
                Text(verbatim: name)
                Spacer()
                Text(verbatim: "\(n)").foregroundStyle(.secondary).font(.caption)
            }
        } icon: {
            Image(systemName: icon)
        }
    }

    /// Rows that fold away under their heading, which is pressed anywhere, not just on its arrow.
    private func fold(_ label: String, icon: String, _ open: Binding<Bool>, @ViewBuilder rows: @escaping () -> some View) -> some View {
        DisclosureGroup(isExpanded: open, content: rows) {
            Button { withAnimation { open.wrappedValue.toggle() } } label: {
                Label(label, systemImage: icon).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(shown(open.wrappedValue))
        }
    }

    private func shown(_ open: Bool) -> String { open ? t("Expanded") : t("Collapsed") }

    /// In the icons' column, so that the name lines up with theirs.
    #if os(macOS)
    private static let (arrowWidth, arrowGap): (CGFloat, CGFloat) = (18, 12)
    #else
    private static let (arrowWidth, arrowGap): (CGFloat, CGFloat) = (30, 6)
    #endif

    /// Folds away what's under an account; the rest of its heading opens its settings.
    private func arrow(_ k: KnownAccount) -> some View {
        let open = !folded.ids.contains(k.id)
        return Button { withAnimation { folded.ids.formSymmetricDifference([k.id]) } } label: {
            Image(systemName: open ? "chevron.down" : "chevron.forward")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .frame(width: Self.arrowWidth)
                .padding(.trailing, Self.arrowGap)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(t("Vaults") + ", " + t("{name} on {host}", ["name": k.username, "host": k.host]))
        .accessibilityValue(shown(open))
    }

    private func heading(_ k: KnownAccount) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: k.username).fontWeight(.semibold)
                Text(verbatim: model.account(k.id) == nil ? k.host + " · " + t("Locked") : k.host).font(.caption).foregroundStyle(.secondary)
            }
            .lineLimit(1)
            Spacer()
            Image(systemName: "gearshape").foregroundStyle(.secondary).font(.caption)
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityHint(t("Account settings"))
        .help(t("Account settings"))
    }

    private func action(_ label: String, icon: String, for k: KnownAccount, _ run: @escaping () -> Void) -> some View {
        Button(action: run) { Label(label, systemImage: icon).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()) }
            .buttonStyle(.plain)
            .accessibilityLabel(model.named(label, k))
    }

    var body: some View {
        List(selection: model.binding(\.nav)) {
            Section {
                Label("All items", systemImage: "square.stack").tag(Nav.all)
                Label("Favorites", systemImage: "star").tag(Nav.favorites)
                // What's near this device, once an item has a location with coordinates.
                if model.hasPlaces { Label("Nearby", systemImage: "location").tag(Nav.nearby) }
                // A row per kind the vaults hold, counting what's outside Archive.
                if !model.kinds.isEmpty {
                    fold(t("Categories"), icon: "square.grid.2x2", $categoriesOpen) {
                        ForEach(model.kinds, id: \.name) { k in
                            counted(kindPlural(k.name), icon: kindIcon(k.name, k.icon), k.n).tag(Nav.kind(k.name))
                        }
                    }
                }
            }
            // Each account over its vaults, *New vault* and *People*; it opens its settings, where a locked one unlocks.
            ForEach(model.known) { k in
                Section {
                    let open = model.account(k.id) != nil
                    HStack(spacing: 0) {
                        if open { arrow(k) }
                        heading(k)
                            #if os(iOS)
                            // Its own tap: a finger's next to the arrow is the arrow's otherwise, over a short name too.
                            .onTapGesture { model.nav = .account(k.id) }
                            #endif
                    }
                    .tag(Nav.account(k.id))
                    if !open {
                        action(t("Unlock"), icon: "lock.open", for: k) { model.nav = .account(k.id) }
                    }
                    let shown = open && !folded.ids.contains(k.id)
                    ForEach(shown ? model.vaults.filter { $0.accountId == k.id } : [], id: \.key) { v in
                        counted(vaultName(v.name), icon: v.members.count > 1 ? "person.2" : "lock", Int(v.itemCount))
                            .tag(Nav.vault(account: v.accountId, id: v.id))
                            // Items dragged from the list move here (UI.md "Selecting many"): the vault under the pointer lights up.
                            .onDrop(of: [UTType(exportedAs: AppModel.dragType)], isTargeted: Binding(get: { target == v.key }, set: { over in
                                if over, model.dragging.map({ model.canTake(v, $0.refs) }) == true { target = v.key } else if target == v.key { target = nil }
                            })) { model.drop($0, on: v) }
                            .listRowBackground(target == v.key ? RoundedRectangle(cornerRadius: 6).fill(Palette.accent.opacity(0.3)) : nil)
                    }
                    if shown {
                        action(t("New vault"), icon: "plus", for: k) { creating = k.id }
                        Label("People", systemImage: "person.2").tag(Nav.people(k.id)).accessibilityLabel(model.named(t("People"), k))
                    }
                }
            }
            if !model.tagCounts.isEmpty {
                Section {
                    fold(t("Tags"), icon: "tag", $tagsOpen) {
                        ForEach(model.tagCounts, id: \.name) { tag in
                            counted(tag.name, icon: "tag", tag.n)
                                .tag(Nav.tag(tag.name))
                                .contextMenu { TagMenuItems(tag: tag.name) }
                        }
                    }
                }
            }
            Section {
                Label("Watchtower", systemImage: "binoculars").badge(model.watch.count).tag(Nav.watchtower)
                Label("Inbox", systemImage: "tray").badge(model.inboxCount).tag(Nav.inbox)
                Label("Vaults and sharing", systemImage: "person.2").tag(Nav.vaults)
                Label("Agents", systemImage: "cpu").tag(Nav.agents)
                #if !os(macOS)
                Label("Archive", systemImage: "archivebox").tag(Nav.archive)
                Label("Recently Deleted", systemImage: "trash").tag(Nav.trash)
                #endif
            }
            #if os(macOS)
            // Last, as on the other desktops (UI.md "Desktop sidebar").
            Section {
                Label("Archive", systemImage: "archivebox").tag(Nav.archive)
                Label("Recently Deleted", systemImage: "trash").tag(Nav.trash)
            }
            #endif
        }
        .listStyle(.sidebar)
        #if os(macOS)
        // ← and → on an account fold and unfold it, as on an outline's rows (the other way round in Arabic).
        .onKeyPress(keys: [.leftArrow, .rightArrow]) { press in
            guard case .account(let id)? = model.nav, model.account(id) != nil else { return .ignored }
            withAnimation { if (press.key == .leftArrow) == (direction == .leftToRight) { folded.ids.insert(id) } else { folded.ids.remove(id) } }
            return .handled
        }
        #endif
        .modifier(NewVaultDialog(account: $creating) { model.nav = .vault(account: $0, id: $1) })
        .scrollContentBackground(.hidden)
        .background(Palette.surface)
        #if os(iOS)
        // iPad: *Send feedback* at the sidebar's foot too (UI.md "Feedback").
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Button { Feedback.send(model) } label: { Label("Send Feedback", systemImage: "bubble.left").frame(maxWidth: .infinity, alignment: .leading) }
                .buttonStyle(.plain)
                .foregroundStyle(Palette.accent)
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
                .background(Palette.surface)
        }
        #endif
        .navigationTitle("Plaintext")
        .toolbar {
            #if os(iOS)
            ToolbarItem(placement: .topBarLeading) {
                // A page of the sidebar's like its rows, so they take its place: pushed from here it would stay over theirs.
                Button(action: gear) { Image(systemName: "gearshape") }.accessibilityLabel("Settings").accessibilityIdentifier("settings")
            }
            #endif
        }
    }
}

// MARK: Items

struct ItemList: View {
    @EnvironmentObject var model: AppModel
    @FocusState private var searchFocused: Bool
    @State private var importing = false
    @State private var choosing = false
    @State private var merging: Merging?
    /// A letter typed in the list moved the keyboard to the search: its caret goes after the text once it's there.
    @State private var caretPending = false
    @Environment(\.split) private var split
    #if os(macOS)
    @Environment(\.controlActiveState) private var active
    @FocusState private var listFocused: Bool
    /// Where ⇧-click and ⇧↑↓ ranges start (the item clicked or opened last), and the end ⇧↑↓ moves.
    @State private var anchor: String?
    @State private var lead: String?
    #endif

    @ViewBuilder
    private var listContent: some View {
        let favorites = model.nav == .all && model.query.isEmpty ? model.items.filter(\.favorite) : []
        let rest = favorites.isEmpty ? model.items : model.items.filter { !$0.favorite }
        Group {
            if emptyHere {
                EmptyItems(importing: $importing)
            } else {
                #if os(macOS)
                macList(favorites, rest)
                #else
                phoneList(favorites, rest)
                #endif
            }
        }
    }

    #if os(iOS)
    /// The iPhone's and iPad's list (the Mac's is `macList`). Beside the item, a tap opens one and ⌘-click or ⇧-click
    /// picks several; on a phone, *Select*'s taps.
    private func phoneList(_ favorites: [ItemSummary], _ rest: [ItemSummary]) -> some View {
        List(selection: split || model.selecting ? model.listSelection : .constant(Set<String>())) {
            if !favorites.isEmpty {
                Section("Favorites") { ForEach(favorites, id: \.key) { row($0) } }
            }
            Section(favorites.isEmpty ? "" : t("All items")) { ForEach(rest, id: \.key) { row($0) } }
            if model.nav == .trash {
                Section {} footer: { Text(EmptyItems.trashNote) }
            } else if model.nav == .nearby {
                Section {} footer: { NearbyNote(locator: model.locator) }
            }
        }
        .listStyle(.insetGrouped)
        .modifier(SelectMode(on: model.selecting))
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
    }
    #endif

    var body: some View {
        listContent
        .modifier(VaultBar())
        .safeAreaInset(edge: .bottom, spacing: 0) {
            // A phone's selection: what the item pane offers beside the list.
            if model.selecting && !split { selectionBar }
        }
        .modifier(MoveMany(isPresented: $choosing, refs: model.pickedRefs))
        .sheet(item: $merging) { MergeSheet(of: $0) }
        // ⌘A selects only while a list is on screen.
        .onAppear { model.listsShown += 1 }
        .onDisappear { model.listsShown -= 1 }
        .safeAreaInset(edge: .top, spacing: 0) {
            if split {
                VStack(spacing: 0) {
                    searchField
                    #if os(macOS)
                    // Over the lists a new person starts in, not over a search (UI.md "Getting started").
                    if everyday && model.query.isEmpty { GettingStarted { importing = true } }
                    // A sync asked for by hand (⌘R); the automatic ones say nothing, and problems go on the banner.
                    if model.syncing && model.syncByHand { Working(text: t("Syncing…")).padding(.horizontal, 12).padding(.bottom, 8) }
                    #endif
                }
                .background(Palette.bg)
            } else if kindChips {
                // (A point down: a scroll view right at the navigation bar reaches up under it, and iOS 27 then draws none
                // of its chips at most launches.)
                KindChips().padding(.top, 1).background(Palette.bg)
            }
        }
        .modifier(PhoneSearch(enabled: !split, query: model.binding(\.query)))
        // Back in the app, perhaps somewhere else, or with the permission given in Settings. On a Mac the system's own
        // question brings the app back too, so not while it's asking.
        #if os(iOS)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willEnterForegroundNotification)) { _ in
            if model.nav == .nearby && !model.locked { model.findNearby() }
        }
        #else
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            if model.nav == .nearby && !model.locked && model.locator.state != .finding { model.findNearby() }
        }
        #endif
        .refreshable {
            if model.nav == .nearby { model.findNearby() }
            await model.syncAll(quiet: false)
        }
        .navigationTitle(split ? model.navTitle : "")
        .modifier(ListToolbar(importing: $importing))
        .onChanged(of: model.focusSearch) { _, f in
            if f { searchFocused = true; model.focusSearch = false }
        }
        .onChanged(of: searchFocused) { _, f in
            #if os(macOS)
            // Only while this window has the keyboard: ⌘A in Settings or a sheet is that field's.
            model.searching = f && active == .key
            if f && caretPending { caretPending = false; Desktop.caretToEnd() }
            #else
            model.searching = f
            #endif
        }
        #if os(macOS)
        .onChanged(of: active) { _, a in model.searching = searchFocused && a == .key }
        #endif
        // Into starts on the vault in view.
        .sheet(isPresented: $importing) { ImportView(shown: model.vaultInView) }
    }

    /// Categories at the top, where there's no sidebar to have them (UI.md "Home"), and while it would narrow something.
    private var kindChips: Bool {
        guard !split, !model.selecting, model.kinds.count > 1 else { return false }
        switch model.nav ?? .all {
        case .all, .kind: return true
        default: return false
        }
    }

    /// Under the list while selecting on a phone: *Move to vault…*, *Merge…* and *Delete*, for every item picked.
    private var selectionBar: some View {
        let refs = model.pickedRefs
        // Read-only vaults' items can be none of them; one move at a time.
        let off = !refs.contains { model.canEdit($0) }
        let why = model.mergeOff(refs)
        let move = Button(t("Move to vault…")) { choosing = true }.disabled(off || model.moving != nil)
        let merge = Button(t("Merge…")) { merging = model.merging(refs) }.disabled(Set(refs.map(\.item)).count < 2 || why != nil)
        let delete = Button(t("Delete"), role: .destructive) { model.deleteMany(refs) }.disabled(off || model.deleting)
        return VStack(spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack { move; Spacer(); merge; Spacer(); delete }
                VStack(spacing: 14) { move; merge; delete }
            }
            if let why { Text(why).font(.footnote).foregroundStyle(Palette.muted).multilineTextAlignment(.center) }
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .background(.bar)
    }

    /// The empty state in the list's place. On the Mac it shows in the item pane instead (`SplitHome.detail`), or in
    /// both panes' place.
    private var emptyHere: Bool {
        #if os(macOS)
        return false
        #else
        return model.items.isEmpty
        #endif
    }

    /// The lists a new person starts in, where Getting started shows (not Favorites, Archive or Recently Deleted).
    private var everyday: Bool {
        switch model.nav ?? .all {
        case .all, .vault, .tag: return true
        default: return false
        }
    }

    #if os(macOS)
    /// The Mac's list: rows in a lazy stack rather than a List, which built and measured every row again on each change
    /// (with 1,400 items a search key stalled the window for 50–90 ms, a search started or cleared for 0.3–0.6 s, #1813).
    /// It keeps the List's ways: a click opens an item, ⌘-click and ⇧-click pick several, ↑↓ move (⇧↑↓ a range), the
    /// open item scrolls into view, rows drag onto a vault, and a right-click has the row's quick actions.
    private func macList(_ favorites: [ItemSummary], _ rest: [ItemSummary]) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if !favorites.isEmpty {
                        sectionTitle(Text("Favorites"))
                        ForEach(favorites, id: \.key) { macRow($0) }
                        sectionTitle(Text(t("All items")))
                    }
                    ForEach(rest, id: \.key) { macRow($0) }
                    if model.nav == .trash {
                        Text(EmptyItems.trashNote).font(.footnote).foregroundStyle(Palette.muted).padding(.horizontal, 18).padding(.vertical, 12)
                    } else if model.nav == .nearby {
                        NearbyNote(locator: model.locator).font(.footnote).foregroundStyle(Palette.muted).padding(.horizontal, 18).padding(.vertical, 12)
                    }
                }
                .padding(.bottom, 8)
            }
            .focusable()
            .focusEffectDisabled()
            .focused($listFocused)
            // ↑↓ open the next item (⇧ picks a range); typing goes to the search, and Escape clears it (UI.md "Keyboard-first").
            .onKeyPress(keys: [.upArrow, .downArrow]) { press in step(press, proxy) }
            .onKeyPress(phases: .down) { press in typed(press) }
            .onExitCommand(perform: clearSearch)
            .onChanged(of: model.selection, initial: true) { _, s in
                guard let s else { return }
                (anchor, lead) = (s, nil)
                proxy.scrollTo(s)
            }
            // ⌘A picks every item the list shows while it has the keyboard, as in the search (`AppCommands`).
            .onChanged(of: listFocused) { _, f in model.listFocused = f && active == .key }
            .onChanged(of: active) { _, a in model.listFocused = listFocused && a == .key }
            .onDisappear { model.listFocused = false }
        }
        .background(Palette.bg)
    }

    private func sectionTitle(_ text: Text) -> some View {
        text.font(.subheadline.weight(.semibold)).foregroundStyle(Palette.muted)
            .padding(.horizontal, 18)
            .padding(.top, 14)
            .padding(.bottom, 6)
            .accessibilityAddTraits(.isHeader)
    }

    /// (The Mac always shows list and item side by side: `split` is the iPad's.)
    @ViewBuilder
    private func macRow(_ s: ItemSummary) -> some View {
        let picked = model.listSelection.wrappedValue.contains(s.key)
        let row = ItemRow(item: s)
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .background { if picked { RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Palette.accent.opacity(0.22)) } }
            .padding(.horizontal, 8)
            .background(Palette.surface)
            .overlay(alignment: .bottom) { if !picked { Palette.line.frame(height: 1).padding(.leading, 70).padding(.trailing, 8) } }
            .contentShape(Rectangle())
            .onTapGesture { click(s.key) }
            .contextMenu { QuickActions(item: s) }
            .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { click(s.key) }
        if model.nav != .trash {
            // Onto a vault in the sidebar: the item, or the selection it's part of.
            row.onDrag { model.startDrag(s) } preview: { DragLabel(item: s, count: model.dragRefs(s).count) }
        } else {
            row
        }
    }

    /// A row clicked: it opens, or with ⌘ it's added or taken off the items picked, or with ⇧ the range from the last one
    /// clicked or opened is picked.
    private func click(_ key: String) {
        listFocused = true
        let flags = NSEvent.modifierFlags
        let command = flags.contains(.command)
        let picked = Desktop.clicked(key, picked: model.listSelection.wrappedValue, command: command, shift: flags.contains(.shift),
                                     anchor: anchor ?? model.selection, keys: model.shownKeys)
        if command { anchor = key }
        lead = nil
        model.listSelection.wrappedValue = picked
    }

    /// ↑ or ↓ in the list: the next item opens, or with ⇧ the range grows or shrinks to it.
    private func step(_ press: KeyPress, _ proxy: ScrollViewProxy) -> KeyPress.Result {
        let keys = model.shownKeys
        guard !keys.isEmpty else { return .ignored }
        // (A range's end a search has since taken out: from the open item, or the range's start.)
        let from = lead.flatMap { keys.contains($0) ? $0 : nil } ?? model.selection ?? anchor
        let i = from.flatMap { keys.firstIndex(of: $0) } ?? -1
        let next = keys[min(max(i + (press.key == .upArrow ? -1 : 1), 0), keys.count - 1)]
        if press.modifiers.contains(.shift), let r = Desktop.range(anchor ?? model.selection, next, keys) {
            model.listSelection.wrappedValue = r
            lead = next
            proxy.scrollTo(next)
        } else {
            model.selection = next
        }
        return .handled
    }

    private func clearSearch() {
        // An earlier version open in the item's place: Escape goes back to the item first (UI.md "Item detail" → History).
        if model.openVersion != nil { model.openVersion = nil; return }
        // Several picked: Escape goes back to one first (UI.md "Selecting many").
        if model.picked.count > 1 { model.endSelection(); return }
        model.query = ""
        model.searchHeld = false
    }

    /// A letter typed with the list focused starts (or goes on with) the search.
    private func typed(_ press: KeyPress) -> KeyPress.Result {
        guard press.modifiers.isDisjoint(with: [.command, .control]), let text = Desktop.searchText(press.characters) else { return .ignored }
        model.query += text
        if searchFocused { Desktop.caretToEnd() } else { caretPending = true; searchFocused = true }
        return .handled
    }
    #endif

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(Palette.muted)
            TextField("Search", text: model.binding(\.query))
                .textFieldStyle(.plain)
                .plainInput()
                .focused($searchFocused)
            if !model.query.isEmpty {
                Button { model.query = "" } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain)
                    .foregroundStyle(Palette.muted)
                    .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, 10)
        .frame(height: 34)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Palette.bg)
        #if os(macOS)
        // Type to search on the Mac. Not on a touch screen, where it would put the keyboard over the list at each
        // launch and each unfold of an iPhone Duo (⌘F still finds on an iPad's keyboard).
        .onAppear {
            searchFocused = true
            model.focusSearch = false
            // Typed over an empty list's place: the search goes on from the end of what's there.
            if !model.query.isEmpty { Desktop.caretToEnd() }
        }
        .onExitCommand(perform: clearSearch)
        // ↑↓ from the search move through the list, as they do in it.
        .onKeyPress(keys: [.upArrow, .downArrow]) { press in
            let keys = model.shownKeys
            guard !keys.isEmpty else { return .ignored }
            // (Several picked: from the first of them.)
            let i = (model.selection ?? keys.first { model.picked.contains($0) }).flatMap { keys.firstIndex(of: $0) } ?? -1
            model.selection = keys[min(max(i + (press.key == .upArrow ? -1 : 1), 0), keys.count - 1)]
            return .handled
        }
        #endif
    }

    #if os(iOS)
    @ViewBuilder
    private func row(_ s: ItemSummary) -> some View {
        Group {
            if split && model.nav != .trash {
                // Onto a vault in the sidebar: the item, or the selection it's part of.
                // (`draggable` starts no drag in a Mac list.)
                ItemRow(item: s).onDrag { model.startDrag(s) } preview: { DragLabel(item: s, count: model.dragRefs(s).count) }
            } else if split || model.selecting {
                ItemRow(item: s)
            } else {
                NavigationLink(value: s.ref) { ItemRow(item: s) }
            }
        }
        .tag(s.key)
        // The row's own background hides the list's highlight: the selected ones are tinted here.
        .listRowBackground(split && model.listSelection.wrappedValue.contains(s.key) ? Palette.accent.opacity(0.22) : Palette.surface)
        .contextMenu { QuickActions(item: s) }
        .swipeActions(edge: .leading) {
            if s.hasPassword {
                Button { model.copyField(s.ref, "password") } label: { Label("Copy password", systemImage: "key") }.tint(Palette.accent)
            }
        }
        .swipeActions(edge: .trailing) {
            if model.canEdit(s.ref) && s.trashed > 0 {
                Button { model.restore(s.ref) } label: { Label("Restore", systemImage: "arrow.uturn.backward") }.tint(Palette.accent)
            } else if model.canEdit(s.ref) {
            Button { model.setFlags(s.ref, favorite: !s.favorite, archived: s.archived) } label: {
                Label(s.favorite ? t("Unfavorite") : t("Favorite"), systemImage: s.favorite ? "star.slash" : "star")
            }
            .tint(.yellow)
            Button { model.setFlags(s.ref, favorite: s.favorite, archived: !s.archived) } label: {
                Label(s.archived ? t("Unarchive") : t("Archive"), systemImage: "archivebox")
            }
            .tint(Palette.muted)
            }
        }
    }
    #endif
}

/// *All items* and each kind there is, one filled in: opens that list, and the search typed stays.
private struct KindChips: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let on = model.nav ?? .all
        ScrollViewReader { proxy in
            Chips {
                chip(t("All items"), .all, on)
                ForEach(model.kinds, id: \.name) { chip(kindPlural($0.name), .kind($0.name), on) }
            }
            .onChanged(of: on, initial: true) { _, on in withAnimation { proxy.scrollTo(on, anchor: .center) } }
        }
    }

    private func chip(_ name: String, _ nav: Nav, _ on: Nav) -> some View {
        Chip(name: name, on: nav == on) { model.nav = nav }.id(nav)
    }
}

/// A row of `Chip`s that scrolls sideways.
struct Chips<Content: View>: View {
    var inset: CGFloat = 16
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: 8) { content }.padding(.horizontal, inset) }
    }
}

struct Chip: View {
    let name: String
    var on = false
    let run: () -> Void

    var body: some View {
        Button(action: run) {
            Text(verbatim: name)
                .font(.subheadline.weight(.medium))
                .lineLimit(1)
                .foregroundStyle(on ? Palette.accentFg : Palette.fg)
                .padding(.horizontal, 14)
                .padding(.vertical, 7)
                .background(on ? Palette.accent : Palette.surface, in: Capsule())
                .overlay { if !on { Capsule().strokeBorder(Palette.line) } }
                #if os(iOS)
                .frame(minHeight: 44)
                #endif
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

#if os(iOS)
/// *Select*'s edit mode, turned on and off in an update of its own, right after the one that changed `on`: a List that
/// gets it along with the rest of that change can miss it until its next update, a tap's, which it then clears (#1824).
/// Read-only, and none when off, so a two-finger swipe can't turn it on by itself.
private struct SelectMode: ViewModifier {
    let on: Bool
    @State private var active: Bool

    init(on: Bool) {
        self.on = on
        _active = State(initialValue: on)
    }

    func body(content: Content) -> some View {
        content.environment(\.editMode, active ? .constant(.active) : nil).onChanged(of: on) { _, on in active = on }
    }
}
#endif

/// What the pointer carries in a drag onto a vault: the item's title, or how many.
private struct DragLabel: View {
    let item: ItemSummary
    let count: Int

    var body: some View {
        let n = count
        Label(n == 1 ? (item.title.isEmpty ? t("Untitled") : item.title) : t("{n} items", n: n), systemImage: n == 1 ? kindIcon(item.kind, item.icon) : "square.stack")
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(Palette.surface, in: Capsule())
    }
}

/// The item pane with several items selected: how many, and what can be done to all of them.
struct ManySelected: View {
    @EnvironmentObject var model: AppModel
    @State private var choosing = false
    @State private var merging: Merging?

    var body: some View {
        let refs = model.pickedRefs
        // Read-only vaults' items can be none of them; one move at a time.
        let off = !refs.contains { model.canEdit($0) }
        let why = model.mergeOff(refs)
        let move = Button(t("Move to vault…")) { choosing = true }.disabled(off || model.moving != nil)
        let merge = Button(t("Merge…")) { merging = model.merging(refs) }.disabled(Set(refs.map(\.item)).count < 2 || why != nil)
        let delete = Button(t("Delete"), role: .destructive) { model.deleteMany(refs) }.disabled(off || model.deleting)
        VStack(spacing: 16) {
            Image(systemName: "checkmark.circle").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
            Text(t("{n} items selected", n: refs.count)).font(.title3.weight(.semibold)).foregroundStyle(Palette.fg)
            #if os(macOS)
            Text(t("⌘+click adds or removes an item, and Shift+click selects a range. Escape goes back to one."))
                .multilineTextAlignment(.center)
                .foregroundStyle(Palette.muted)
                .frame(maxWidth: 320)
            #endif
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) { move; merge; delete }
                VStack(spacing: 12) { move; merge; delete }
            }
            .buttonStyle(.bordered)
            if let why { Text(why).font(.footnote).foregroundStyle(Palette.muted).multilineTextAlignment(.center) }
        }
        // Escape anywhere in the window goes back to one item.
        .background { Button("") { model.endSelection() }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true) }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg)
        .modifier(MoveMany(isPresented: $choosing, refs: refs))
        .sheet(item: $merging) { MergeSheet(of: $0, opens: true) }
    }
}

private struct PhoneSearch: ViewModifier {
    let enabled: Bool
    @Binding var query: String
    func body(content: Content) -> some View {
        // (Inline: a large title, which is empty here, would leave its room blank and hide the search until a pull.)
        if enabled { content.background(SearchWatch()).searchable(text: $query, prompt: t("Search")).inlineTitle() } else { content }
    }
}

/// The phone's search field has the keyboard: its ⌘A selects text, not items.
private struct SearchWatch: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.isSearching) private var searching
    /// The list swaps with its empty state as results come and go: only the newest watcher speaks.
    @State private var id = UUID()
    var body: some View {
        Color.clear
            .onChanged(of: searching) { _, s in model.searching = s }
            .onAppear { model.searchWatch = id; model.searching = searching }
            // Gone (an item opened over it, a fold): nothing here has the keyboard.
            .onDisappear { if model.searchWatch == id { model.searching = false } }
    }
}

struct QuickActions: View {
    @EnvironmentObject var model: AppModel
    let item: ItemSummary

    var body: some View {
        if item.hasUsername { Button { model.copyField(item.ref, "username") } label: { Label("Copy username", systemImage: "person") } }
        if item.hasPassword { Button { model.copyField(item.ref, "password") } label: { Label("Copy password", systemImage: "key") } }
        if item.hasTotp { Button { model.copyField(item.ref, "totp") } label: { Label("Copy one-time code", systemImage: "clock") } }
        if model.canEdit(item.ref) && item.trashed > 0 {
            Divider()
            Button { model.restore(item.ref) } label: { Label("Restore", systemImage: "arrow.uturn.backward") }
            Button(role: .destructive) { model.purging = item } label: { Label("Delete for good", systemImage: "trash") }
        } else if model.canEdit(item.ref) {
            Divider()
            Button { model.setFlags(item.ref, favorite: !item.favorite, archived: item.archived) } label: {
                Label(item.favorite ? t("Remove from Favorites") : t("Add to Favorites"), systemImage: "star")
            }
            Button { model.edit(item.ref) } label: { Label("Edit", systemImage: "pencil") }
            Button(role: .destructive) { model.delete(item.ref, title: item.title) } label: { Label("Delete", systemImage: "trash") }
        }
    }
}

/// Equatable: a list redrawn (a search key, a reload) skips the rows whose item is the same. What else it shows
/// (`secondary`) it reads from the model, so a change there redraws it anyway.
struct ItemRow: View, Equatable {
    @EnvironmentObject var model: AppModel
    let item: ItemSummary
    /// Names its vault whatever list is open.
    var vault = false

    static func == (a: ItemRow, b: ItemRow) -> Bool { a.item == b.item }

    var body: some View {
        HStack(spacing: 12) {
            SiteTile(icons: model.icons, title: item.title, brand: item.brand, account: item.accountId, host: item.iconHost)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(itemTitle: item.title).font(.body.weight(.medium)).foregroundStyle(Palette.fg).lineLimit(1)
                        #if os(macOS)
                        .help(item.title.isEmpty ? t("Untitled") : item.title) // a title cut short, in full (UI.md "List width")
                        #endif
                    if item.favorite { Image(systemName: "star.fill").font(.caption2).foregroundStyle(.yellow).accessibilityLabel("Favorite") }
                }
                Text(secondary).font(.subheadline).foregroundStyle(Palette.muted).lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 52)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    private var secondary: String {
        if !vault, model.nav == .nearby, let m = model.distances[item.key] {
            return [distanceText(m), item.subtitle].filter { !$0.isEmpty }.joined(separator: " · ")
        }
        if !vault, case .vault = model.nav ?? .all { return item.subtitle }
        return model.secondary(item)
    }
}

struct EmptyItems: View {
    static var trashNote: String { t("Deleted items stay here for 30 days, then they're deleted for good.") }
    @EnvironmentObject var model: AppModel
    @Binding var importing: Bool
    /// In the list's and the item's place (the Mac's empty list, no search).
    var span = false
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif

    var body: some View {
        if model.nav == .nearby && model.query.isEmpty {
            NearbyEmpty(locator: model.locator)
        } else {
            #if os(macOS)
            desktop
            #else
            phone
            #endif
        }
    }

    #if os(macOS)
    /// An empty list's title and what to do about it, as the other desktop apps say it.
    private var text: (String, String) {
        switch model.nav ?? .all {
        case .favorites: return (t("No favorites yet"), t("Star an item to keep it here."))
        case .archive: return (t("Nothing archived"), t("Archived items stay out of the way, but they're still here and in search."))
        case .trash: return (t("Nothing deleted"), t("Deleted items stay here for 30 days."))
        default: return (t("No items yet"), t("Add your first login, or import from 1Password or Bitwarden."))
        }
    }

    /// All items, or a vault you can add to.
    private var offers: Bool {
        switch model.nav ?? .all {
        case .all: return true
        case .vault: return model.importTarget != nil
        default: return false
        }
    }

    private var desktop: some View {
        VStack(spacing: 0) {
            // Over the empty state, without the import step it offers already.
            if span && offers { GettingStarted(withImport: false) { importing = true }.padding(.top, 12) }
            VStack(spacing: 14) {
                Image(systemName: model.nav == .trash ? "trash" : model.nav == .favorites ? "star" : model.nav == .archive ? "archivebox" : "key.horizontal")
                    .font(.system(size: 40, weight: .light))
                    .foregroundStyle(Palette.accent)
                Text(text.0).font(.title3.weight(.semibold))
                Text(text.1).multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 320)
                if offers {
                    HStack(spacing: 10) {
                        Button(t("New item")) { model.newItem() }.buttonStyle(.borderedProminent)
                        Button(t("Import…")) { importing = true }
                    }
                    .disabled(model.accounts.isEmpty)
                }
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(Palette.bg)
        // Typing here starts a search, which brings the list back (UI.md "Keyboard-first").
        .focusable(span)
        .focusEffectDisabled()
        .focused($focused)
        .onAppear { if span { focused = true } }
        .onKeyPress(phases: .down) { press in
            guard span, press.modifiers.isDisjoint(with: [.command, .control]), let text = Desktop.searchText(press.characters) else { return .ignored }
            model.searchHeld = true
            model.query += text
            return .handled
        }
    }
    #endif

    private var phone: some View {
        VStack(spacing: 16) {
            Image(systemName: !model.query.isEmpty ? "magnifyingglass" : model.nav == .trash ? "trash" : "key.horizontal").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
            if model.query.isEmpty && model.nav == .trash {
                Text(Self.trashNote).multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 300)
            } else if model.query.isEmpty {
                Text("Add your first login, or import from 1Password or Bitwarden.")
                    .multilineTextAlignment(.center)
                    .foregroundStyle(Palette.muted)
                    .frame(maxWidth: 300)
                VStack(spacing: 10) {
                    Button("Add a login") { model.newItem() }.buttonStyle(PrimaryButtonStyle())
                    Button("Import") { importing = true }.buttonStyle(SecondaryButtonStyle())
                }
                .frame(maxWidth: 280)
            } else {
                Text(t("Nothing matches “{query}”.", ["query": model.query])).foregroundStyle(Palette.muted)
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg)
    }
}

extension Text {
    /// An item's title: isolated, so a Latin one keeps its order in a right-to-left line ("Disney+", not "+Disney" in
    /// Arabic), with the title itself as what VoiceOver (and the UI tests) read.
    init(itemTitle s: String) {
        self = Text(verbatim: s.isEmpty ? t("Untitled") : "\u{2068}\(s)\u{2069}").accessibilityLabel(s.isEmpty ? t("Untitled") : s)
    }
}
