import SwiftUI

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

    var body: some View {
        Group {
            if split {
                SplitHome()
            } else {
                PhoneHome(tab: $tab, watchPath: $watchPath)
            }
        }
        .environment(\.split, split)
        // Folding or unfolding keeps the place: the sidebar's Watchtower or Inbox is that tab and back, the open item
        // stays open (the phone's Items stack follows model.selection; one opened from Watchtower is selected under All
        // items, as the columns' Watchtower does), and the editor's sheet hangs above the switch.
        .onChange(of: split) { _, split in
            if split {
                switch tab {
                case .watchtower:
                    if let r = watchPath.last { model.nav = .all; model.selection = r.id } else { model.nav = .watchtower }
                case .inbox: model.nav = .inbox
                default: break
                }
                watchPath = []
            } else {
                switch model.nav {
                case .watchtower?: tab = .watchtower; model.nav = .all
                case .inbox?: tab = .inbox; model.nav = .all
                case .agents?, .vaults?: tab = .settings; model.nav = .all
                default: tab = .items
                }
            }
        }
        .sheet(item: $model.editor) { req in
            ItemEditor(request: req)
                #if os(macOS)
                .frame(minWidth: 560, minHeight: 640)
                #endif
        }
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
            NavigationStack(path: Binding(get: { model.summary(model.selection).map { [$0.ref] } ?? [] }, set: { model.selection = $0.last?.id })) {
                ItemList()
                    .navigationDestination(for: ItemRef.self) { ItemDetail(ref: $0) }
            }
            .tabItem { Label("Items", systemImage: "key.horizontal") }
            .tag(PhoneTab.items)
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
            NavigationStack { SettingsView() }
                .tabItem { Label("Settings", systemImage: "gearshape") }
                .tag(PhoneTab.settings)
        }
    }
}

/// The phone's vault picker: All vaults, Favorites, then each account's vaults.
struct VaultMenu: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        Menu {
            Picker("Show", selection: $model.nav) {
                Label("All items", systemImage: "square.stack").tag(Nav?.some(.all))
                Label("Favorites", systemImage: "star").tag(Nav?.some(.favorites))
            }
            ForEach(model.accounts, id: \.id) { a in
                Section(model.accounts.count > 1 ? "\(a.username)@\(a.server.components(separatedBy: "://").last ?? "")" : t("Vaults")) {
                    Picker("Vaults", selection: $model.nav) {
                        ForEach(model.vaults.filter { $0.accountId == a.id }, id: \.key) { v in
                            Label(vaultName(v.name), systemImage: v.members.count > 1 ? "person.2" : "lock").tag(Nav?.some(.vault(account: v.accountId, id: v.id)))
                        }
                    }
                }
            }
            Section {
                Picker("More", selection: $model.nav) {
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
    }

    var title: String { model.navTitle }
}

// MARK: Mac and iPad

struct SplitHome: View {
    @EnvironmentObject var model: AppModel
    @State var columns = NavigationSplitViewVisibility.all

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            Sidebar()
                .navigationSplitViewColumnWidth(min: 200, ideal: 230)
        } content: {
            Group {
                switch model.nav ?? .all {
                case .watchtower: WatchtowerView()
                case .inbox: InboxView()
                case .agents: AgentsView()
                case .vaults: VaultsView()
                default: ItemList()
                }
            }
            .navigationSplitViewColumnWidth(min: 280, ideal: 340)
        } detail: {
            NavigationStack {
                if let s = model.summary(model.selection) {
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
        // Unfolded with an item open: the list and the item, not the sidebar over them (it's a tap away).
        .onAppear { if model.selection != nil { columns = .doubleColumn } }
    }
}

struct Sidebar: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        List(selection: $model.nav) {
            Section {
                Label("All items", systemImage: "square.stack").tag(Nav.all)
                Label("Favorites", systemImage: "star").tag(Nav.favorites)
            }
            ForEach(model.accounts, id: \.id) { a in
                Section(model.accounts.count > 1 ? "\(a.username)@\(a.server.components(separatedBy: "://").last ?? "")" : t("Vaults")) {
                    ForEach(model.vaults.filter { $0.accountId == a.id }, id: \.key) { v in
                        Label {
                            HStack {
                                Text(vaultName(v.name))
                                Spacer()
                                Text(verbatim: "\(v.itemCount)").foregroundStyle(Palette.muted).font(.caption)
                            }
                        } icon: {
                            Image(systemName: v.members.count > 1 ? "person.2" : "lock")
                        }
                        .tag(Nav.vault(account: v.accountId, id: v.id))
                    }
                }
            }
            if !model.tags.isEmpty {
                Section("Tags") {
                    ForEach(model.tags, id: \.self) { t in Label(t, systemImage: "tag").tag(Nav.tag(t)) }
                }
            }
            Section {
                Label("Watchtower", systemImage: "binoculars").badge(model.watch.count).tag(Nav.watchtower)
                Label("Inbox", systemImage: "tray").badge(model.inboxCount).tag(Nav.inbox)
                Label("Vaults and sharing", systemImage: "person.2").tag(Nav.vaults)
                Label("Agents", systemImage: "cpu").tag(Nav.agents)
                Label("Archive", systemImage: "archivebox").tag(Nav.archive)
                Label("Recently Deleted", systemImage: "trash").tag(Nav.trash)
            }
        }
        .listStyle(.sidebar)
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
                NavigationLink { SettingsView() } label: { Image(systemName: "gearshape") }.accessibilityLabel("Settings").accessibilityIdentifier("settings")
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
    @Environment(\.split) private var split

    var body: some View {
        let favorites = model.nav == .all && model.query.isEmpty ? model.items.filter(\.favorite) : []
        let rest = favorites.isEmpty ? model.items : model.items.filter { !$0.favorite }
        Group {
            if model.items.isEmpty {
                EmptyItems(importing: $importing)
            } else {
                List(selection: split ? $model.selection : .constant(nil)) {
                    if !favorites.isEmpty {
                        Section("Favorites") { ForEach(favorites, id: \.key) { row($0) } }
                    }
                    Section(favorites.isEmpty ? "" : t("All items")) { ForEach(rest, id: \.key) { row($0) } }
                    if model.nav == .trash {
                        #if os(macOS)
                        // A Mac List draws a section footer like a header: one bold line, cut with "…". A row wraps.
                        Section { Text(EmptyItems.trashNote).font(.footnote).foregroundStyle(Palette.muted) }
                        #else
                        Section {} footer: { Text(EmptyItems.trashNote) }
                        #endif
                    }
                }
                #if os(iOS)
                .listStyle(.insetGrouped)
                #endif
                .scrollContentBackground(.hidden)
                .background(Palette.bg)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if split { searchField }
        }
        .modifier(PhoneSearch(enabled: !split, query: $model.query))
        .refreshable { await model.syncAll(quiet: false) }
        .navigationTitle(split ? model.navTitle : "")
        .toolbar {
            #if os(iOS)
            if !split { ToolbarItem(placement: .principal) { VaultMenu() } }
            ToolbarItem(placement: .topBarLeading) { FeedbackButton() }
            #else
            ToolbarItem(placement: .automatic) { FeedbackButton() }
            #endif
            ToolbarItem(placement: .primaryAction) {
                Button { model.newItem() } label: { Image(systemName: "plus") }
                    .accessibilityLabel("New item")
                    .disabled(model.accounts.isEmpty)
            }
            if model.syncing || model.saving > 0 {
                ToolbarItem(placement: .status) { ProgressView().controlSize(.small) }
            }
        }
        .onChange(of: model.focusSearch) { _, f in
            if f { searchFocused = true; model.focusSearch = false }
        }
        .onChange(of: searchFocused) { _, f in model.searching = f }
        .sheet(isPresented: $importing) { ImportView() }
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(Palette.muted)
            TextField("Search", text: $model.query)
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
        .onAppear { searchFocused = true }
        #endif
    }

    @ViewBuilder
    private func row(_ s: ItemSummary) -> some View {
        Group {
            if split {
                ItemRow(item: s)
            } else {
                NavigationLink(value: s.ref) { ItemRow(item: s) }
            }
        }
        .tag(s.key)
        .listRowBackground(Palette.surface)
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
}

private struct PhoneSearch: ViewModifier {
    let enabled: Bool
    @Binding var query: String
    func body(content: Content) -> some View {
        if enabled { content.searchable(text: $query, prompt: t("Search")) } else { content }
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

struct ItemRow: View {
    @EnvironmentObject var model: AppModel
    let item: ItemSummary

    var body: some View {
        HStack(spacing: 12) {
            Monogram(title: item.title)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(itemTitle: item.title).font(.body.weight(.medium)).foregroundStyle(Palette.fg).lineLimit(1)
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
        if case .vault = model.nav ?? .all { return item.subtitle }
        let multi = model.accounts.count > 1 || model.vaults.count > 1
        guard multi else { return item.subtitle }
        return [item.subtitle, item.vaultName.isEmpty ? "" : vaultName(item.vaultName)].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

struct EmptyItems: View {
    static var trashNote: String { t("Deleted items stay here for 30 days, then they're deleted for good.") }
    @EnvironmentObject var model: AppModel
    @Binding var importing: Bool

    var body: some View {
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
