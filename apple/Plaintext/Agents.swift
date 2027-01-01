import SwiftUI

struct AgentsView: View {
    @EnvironmentObject var model: AppModel
    @State private var creating: String?
    @State private var disabling: AgentRef?
    @State private var loaded = false

    var body: some View {
        List {
            Section {
                Text("An agent is an account for a script or an AI assistant.\n\nIt reaches only the vaults you give it, and asks you here when it needs more.")
                    .font(.subheadline).foregroundStyle(Palette.muted)
            }
            .listRowBackground(Color.clear)
            ForEach(model.accounts, id: \.id) { a in
                Section(model.accounts.count > 1 ? accountLabel(a) : t("Your agents")) {
                    ForEach(listed(model.agents[a.id] ?? []), id: \.name) { ag in
                        NavigationLink { AgentPage(account: a.id, name: ag.name).leavesWithPage().id("\(a.id)/\(ag.name)") } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Label(ag.name, systemImage: "cpu").font(.body.weight(.medium)).foregroundStyle(Palette.fg)
                                    Spacer()
                                    AgentSwitch(ag: ag) { disabling = AgentRef(account: a.id, name: ag.name) }
                                }
                                Text(agentSummary(ag)).font(.subheadline).foregroundStyle(Palette.muted).multilineTextAlignment(.leading)
                                Text(ag.disabled ? t("Turned off") : !model.verifiedAgents.contains("\(a.id)/\(ag.name)") ? t("Not verified") : lastActive(ag.lastActive))
                                    .font(.caption).foregroundStyle(Palette.muted)
                            }
                            .padding(.vertical, 4)
                        }
                        .listRowBackground(Palette.surface)
                    }
                    Button { creating = a.id } label: { Label("New agent", systemImage: "plus") }.listRowBackground(Palette.surface)
                }
            }
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Agents")
        .overlay { if !loaded { Loading() } }
        .task {
            await model.loadAgents()
            loaded = true
        }
        .refreshable { await model.loadAgents() }
        .modifier(TurnOff(target: $disabling))
        .sheet(item: Binding(get: { creating.map { IdBox(id: $0) } }, set: { creating = $0?.id }), onDismiss: { Task { await model.loadAgents() } }) { NewAgent(account: $0.id) }
    }
}

/// Agents worth a row: one removed (turned off, with no vault left) is gone for good.
func listed(_ l: [AgentInfo]) -> [AgentInfo] { l.filter { !($0.disabled && $0.access.isEmpty) } }

/// "AI agents · uses without seeing", "3 vaults", then "· 2 child agents".
func agentSummary(_ ag: AgentInfo) -> String {
    var s = ag.access.count == 1 ? accessLine(ag.access[0]) : ag.access.isEmpty ? t("No vaults") : t("{n} vaults", n: ag.access.count)
    if !ag.children.isEmpty { s += " · " + t("{n} child agents", n: ag.children.count) }
    return s
}

func lastActive(_ when: UInt64?) -> String { when.map { t("Last active {date}", ["date": date(seconds: $0)]) } ?? t("Not used yet") }

/// An agent's off switch. Turning it off asks first (`TurnOff`, where the list or page is: not from inside a row).
struct AgentSwitch: View {
    let ag: AgentInfo
    let ask: () -> Void

    var body: some View {
        Toggle("On", isOn: Binding(get: { !ag.disabled }, set: { if !$0 { ask() } }))
            .labelsHidden()
            .toggleStyle(.switch)
            .disabled(ag.disabled)
            .accessibilityLabel(ag.disabled ? t("{name} is off", ["name": ag.name]) : t("Turn off {name}", ["name": ag.name]))
    }
}

struct AgentRef: Identifiable, Equatable {
    let account: String
    let name: String
    var id: String { "\(account)/\(name)" }
}

/// Turning an agent off, asked first: off is for good.
struct TurnOff: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var target: AgentRef?
    /// Turning off, one agent or more at once.
    @State private var running = 0

    func body(content: Content) -> some View {
        content
            .overlay { if running > 0 { Pending() } }
            .confirmationDialog(t("Turn off {name}?", ["name": target?.name ?? ""]), isPresented: Binding(get: { target != nil }, set: { if !$0 { target = nil } }), titleVisibility: .visible, presenting: target) { r in
                Button("Turn off", role: .destructive) {
                    running += 1
                    Task {
                        defer { running -= 1 }
                        do { try await model.call { try $0.disableUser(account: r.account, username: r.name) }; await model.loadAgents() } catch { model.show(error) }
                    }
                }
            } message: { _ in
                Text("Its key stops working everywhere. This can't be undone; make a new agent if you need one again.")
            }
    }
}

/// An agent's own page (UI.md "Agents"): on or off, its access per vault, more vaults, the child agents it made, what
/// it did lately, and Remove agent.
struct AgentPage: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let account: String
    let name: String
    @State private var changing: Changing?
    @State private var giving: Giving?
    /// Older activity from Load more, and whether still more waits (`agentActivity`).
    @State private var older: [AgentEvent] = []
    @State private var more: Bool?
    @State private var clearing = false
    @State private var removing = false
    @State private var removingChild: String?
    @State private var disabling: AgentRef?
    /// What's running: "more", "clear", "remove" or a child's name. In the model, so leaving the page and coming back
    /// can't start it twice.
    private var busy: String? { model.working["agent/\(account)/\(name)"] }
    @State private var loaded = false

    private var ag: AgentInfo? { listed(model.agents[account] ?? []).first { $0.name == name } }
    private var managed: [VaultInfo] { model.shareable(account) }

    var body: some View {
        Group {
            if let ag {
                page(ag)
            } else if loaded {
                Text(t("Removed {name}", ["name": name])).foregroundStyle(Palette.muted).frame(maxWidth: .infinity, maxHeight: .infinity).background(Palette.bg)
            } else {
                Loading().frame(maxWidth: .infinity, maxHeight: .infinity).background(Palette.bg)
            }
        }
        .navigationTitle(name)
        .task {
            await model.loadAgents()
            loaded = true
        }
        .modifier(TurnOff(target: $disabling))
        .sheet(item: $changing, onDismiss: { Task { await model.loadAgents(quiet: true) } }) { ChangeAccess(c: $0) }
        .sheet(item: $giving, onDismiss: { Task { await model.loadAgents(quiet: true) } }) { GiveAccess(g: $0) }
    }

    private func page(_ ag: AgentInfo) -> some View {
        // Load more's pages go after the first (which a reload reads again): older than its last event, without repeats.
        let firstEnd = ag.activity.last?.seq ?? .max
        let events = ag.activity + older.filter { $0.seq < firstEnd }
        let hasMore = more ?? ag.moreActivity
        let extra = managed.filter { v in !ag.access.contains { $0.vaultId == v.id } }
        let verified = model.verifiedAgents.contains("\(account)/\(name)")
        return List {
            Section {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(ag.disabled ? t("Turned off") : t("On")).foregroundStyle(Palette.fg)
                        Text(lastActive(ag.lastActive)).font(.caption).foregroundStyle(Palette.muted)
                    }
                    Spacer()
                    AgentSwitch(ag: ag) { disabling = AgentRef(account: account, name: name) }
                }
                // The server alone could list a stranger as yours: only one verified here is given a vault.
                if !ag.disabled && !verified {
                    Text("This agent isn't verified, so it can't be given a vault.").foregroundStyle(Palette.warn)
                    NavigationLink("Verify") { VerifyView(account: account, username: name) }
                }
            }
            .listRowBackground(Palette.surface)

            // Its access, a row per vault; one this account manages opens Change.
            Section {
                if ag.access.isEmpty { Text("It has no vaults of yours.").foregroundStyle(Palette.muted) }
                ForEach(ag.access, id: \.vaultId) { x in
                    let row = VStack(alignment: .leading, spacing: 2) {
                        Text(vaultName(x.vaultName)).foregroundStyle(Palette.fg)
                        Text(policyLine(x)).font(.subheadline).foregroundStyle(Palette.muted).multilineTextAlignment(.leading)
                    }
                    if !ag.disabled && managed.contains(where: { $0.id == x.vaultId }) {
                        Button { changing = Changing(account: account, agent: name, organizer: ag.organizer, access: x) } label: {
                            HStack { row; Spacer(); Image(systemName: "chevron.right").font(.caption).foregroundStyle(Palette.muted) }.contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(busy != nil)
                    } else {
                        row
                    }
                }
                if !ag.disabled && verified && !extra.isEmpty {
                    Button { giving = Giving(account: account, agent: name, organizer: ag.organizer, vaults: extra) } label: {
                        Label("Give access to more vaults", systemImage: "plus.circle")
                    }
                    .disabled(busy != nil)
                }
                // Rows, not a footer: the Mac's cuts a footer to a line.
                Enforced().font(.caption).foregroundStyle(Palette.muted)
            } header: {
                Text("Access")
            }
            .listRowBackground(Palette.surface)

            // The child agents it made, each reading only copies of a few of its items (DESIGN "Agents").
            if !ag.children.isEmpty {
                Section {
                    ForEach(ag.children, id: \.name) { c in child(c) }
                    VStack(alignment: .leading, spacing: 8) {
                        Text(t("{name} made these for its scripts. Each reads only up-to-date copies of the items listed.", ["name": name]))
                        Text(t("They never get more than {name} may, and stop when {name}'s own access ends.", ["name": name]))
                    }
                    .font(.caption).foregroundStyle(Palette.muted)
                } header: {
                    Text("Child agents")
                }
                .listRowBackground(Palette.surface)
            }

            // What it did, from the logs of the vaults you own, newest first, a page at a time.
            Section {
                if events.isEmpty {
                    Text("Nothing yet. What it opens, uses and changes in your vaults shows here.").foregroundStyle(Palette.muted)
                } else {
                    ForEach(events, id: \.seq) { e in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(e.text).foregroundStyle(Palette.fg).lineLimit(3)
                            Text(vaultName(e.vaultName) + " · " + date(seconds: e.ts)).font(.caption).foregroundStyle(Palette.muted)
                        }
                    }
                    if hasMore {
                        Button { loadMore(before: events.last?.seq ?? 0) } label: {
                            HStack { Text("Load more"); if busy == "more" { Waiting() } }
                        }
                        .disabled(busy != nil)
                    }
                    Button("Clear activity", role: .destructive) { clearing = true }
                        .foregroundStyle(Palette.danger)
                        .disabled(busy != nil)
                        .confirmationDialog(t("Clear {name}'s activity?", ["name": name]), isPresented: $clearing, titleVisibility: .visible) {
                            Button("Clear", role: .destructive, action: clear)
                        } message: {
                            Text("It's deleted for good from the vaults you own.\n\nEach vault's own activity notes that you cleared it.")
                        }
                }
                Text("What it used comes from Plaintext's own tools. Code of its own could leave that out.").font(.caption).foregroundStyle(Palette.muted)
            } header: {
                Text("Activity")
            }
            .listRowBackground(Palette.surface)

            // Remove, at the bottom, asked first: its key stops working and it leaves every vault this account manages.
            Section {
                Button(role: .destructive) { removing = true } label: {
                    HStack { Spacer(); Text("Remove agent"); if busy == "remove" { Waiting() }; Spacer() }
                }
                .foregroundStyle(Palette.danger)
                .disabled(busy != nil)
                .confirmationDialog(t("Remove {name}?", ["name": name]), isPresented: $removing, titleVisibility: .visible) {
                    Button("Remove", role: .destructive) { remove(ag) }
                } message: {
                    Text(removeText(ag))
                }
            }
            .listRowBackground(Palette.surface)
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .refreshable { await model.loadAgents() }
    }

    /// A child agent's row: its name, items, level, expiry and last use, and Remove. There's no off switch apart from
    /// that: a child turned off can't come back, so the server deletes its copies with it (DESIGN "Agents").
    private func child(_ c: ChildAgent) -> some View {
        var line = levelText(c.level)
        if c.ask { line += " · " + t("asks you first") }
        if let e = c.expires { line += " · " + t("until {date}", ["date": date(seconds: e)]) }
        line += " · " + lastActive(c.lastActive)
        return HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(c.name).foregroundStyle(Palette.fg)
                Text(c.items.isEmpty ? t("No items") : c.items.joined(separator: ", ")).font(.subheadline).foregroundStyle(Palette.muted)
                Text(line).font(.caption).foregroundStyle(Palette.muted)
            }
            Spacer()
            if busy == c.name {
                Waiting()
            } else {
                Button { removingChild = c.name } label: { Image(systemName: "trash") }
                    .buttonStyle(.borderless)
                    .foregroundStyle(Palette.danger)
                    .disabled(busy != nil)
                    .accessibilityLabel(t("Remove {name}", ["name": c.name]))
                    .confirmationDialog(t("Remove {name}?", ["name": c.name]), isPresented: Binding(get: { removingChild == c.name }, set: { if !$0 { removingChild = nil } }), titleVisibility: .visible) {
                        Button("Remove", role: .destructive) { removeChild(c.name) }
                    } message: {
                        Text("Its key stops working everywhere and its copies are deleted. This can't be undone.")
                    }
            }
        }
    }

    /// The vaults Remove takes it out of: those this account manages.
    private func removed(_ ag: AgentInfo) -> [AgentAccess] { ag.access.filter { x in managed.contains { $0.id == x.vaultId } } }

    /// Whole sentences, one after another.
    private func removeText(_ ag: AgentInfo) -> String {
        let vaults = removed(ag)
        var s = vaults.isEmpty ? t("Its key stops working everywhere.")
            : vaults.count == 1 ? t("Its key stops working everywhere, and {vault} gets a new key.", ["vault": vaultName(vaults[0].vaultName)])
            : t("Its key stops working everywhere, and the {n} vaults it's in get new keys.", n: vaults.count)
        if ag.children.count == 1 { s += " " + t("Its child agent goes too, with its copies.") }
        if ag.children.count > 1 { s += " " + t("Its {n} child agents go too, with their copies.", n: ag.children.count) }
        return s + " " + t("This can't be undone.")
    }

    private func run(_ what: String, _ work: @escaping @MainActor () async throws -> Void) {
        let key = "agent/\(account)/\(name)"
        guard model.working[key] == nil else { return }
        model.working[key] = what
        Task {
            defer { model.working[key] = nil }
            do { try await work() } catch { model.show(error) }
        }
    }

    /// Locked meanwhile: no names over the lock screen.
    private func say(_ text: String, long: Bool = false) { if !model.locked { model.flash(text, long: long) } }

    private func loadMore(before: UInt64) {
        let (a, n) = (account, name)
        run("more") {
            let page = try await model.call { try $0.agentActivity(account: a, name: n, before: before) }
            older += page.events
            more = page.more
        }
    }

    private func clear() {
        let (a, n) = (account, name)
        run("clear") {
            try await model.call { try $0.clearAgentActivity(account: a, name: n) }
            older = []
            more = nil
            say(t("Activity cleared"))
            await model.loadAgents(quiet: true)
        }
    }

    private func remove(_ ag: AgentInfo) {
        let (a, n, off) = (account, name, ag.disabled)
        let vaults = removed(ag).map { ($0.vaultId, vaultName($0.vaultName)) }
        run("remove") {
            // Off first: its key stops working at once, whatever happens to the rest. Each vault is tried even if one
            // fails, and the page is read again either way, so Remove can simply be tried again.
            let failed = try await model.call { app -> [String] in
                if !off { try app.disableUser(account: a, username: n) }
                return vaults.compactMap { v in (try? app.revoke(account: a, vault: v.0, username: n)) == nil ? v.1 : nil }
            }
            say(failed.isEmpty ? t("Removed {name}", ["name": n]) : t("{name} is off, but taking it out of {vaults} failed: try Remove again", ["name": n, "vaults": failed.joined(separator: ", ")]), long: !failed.isEmpty)
            model.reload()
            await model.loadAgents(quiet: true)
            if failed.isEmpty { dismiss() }
        }
    }

    /// Remove child agent `name`: its key stops working and its copies go.
    private func removeChild(_ child: String) {
        let a = account
        run(child) {
            try await model.call { try $0.removeChild(account: a, name: child) }
            say(t("Removed {name}", ["name": child]))
            await model.loadAgents(quiet: true)
        }
    }
}

struct IdBox: Identifiable { let id: String }

/// Shown where a vault to share is picked and there is none but Personal.
let noShareableVault = t("Make another vault to share first.\n\nYour Account vault can't be shared: it holds the login for your Plaintext account.")
func alreadyInAll(_ name: String) -> String { t("{name} already has access to every vault you can share.\n\nTo change what it can do, share that vault with it again from the vault's Members.", ["name": name]) }

extension AppModel {
    /// The vaults of `account` that can be given to an agent: never Personal, which holds this account's own login.
    func shareable(_ account: String) -> [VaultInfo] { vaults.filter { $0.accountId == account && $0.role == .owner && !$0.isAccount } }
}

/// "Names only", as an agent's access says it.
func levelText(_ c: AgentContents) -> String {
    switch c {
    case .names: return t("Names only")
    case .use: return t("Uses without seeing")
    case .see: return t("Sees contents")
    }
}

/// "Vault · names only · adds items · tagged x · until …", as the Linux app's agent row says it.
func accessLine(_ x: AgentAccess) -> String { vaultName(x.vaultName) + " · " + policyLine(x, lowered: true) }

/// "Names only · adds items · tagged x · until …": what it may do in a vault (`lowered`: inside a line).
func policyLine(_ x: AgentAccess, lowered: Bool = false) -> String {
    let p = x.policy
    var s = (lowered ? lower(levelText(p.contents)) : levelText(p.contents)) + " · "
    switch p.changes {
    case .none: s += t("no changes")
    case .add: s += t("adds items")
    case .edit: s += t("edits")
    case .delete: s += t("edits and deletes")
    }
    if !p.tags.isEmpty { s += " · " + t("tagged {tags}", ["tags": p.tags.joined(separator: ", ")]) }
    if p.ask { s += " · " + t("asks you first") }
    if p.compare && p.contents == .names { s += " · " + t("compares values") }
    if let e = x.expires {
        let d = ["date": date(seconds: e)]
        s += " · " + (Double(e) > Date().timeIntervalSince1970 ? t("until {date}", d) : t("expired {date}", d))
    }
    return s
}

/// What an agent may do in one vault, as it's being chosen: the tags as typed.
struct Draft {
    /// Comparing values goes with names only: where it may use secrets, it could compare a value it chose.
    var see: AgentContents { didSet { if see != .names { compare = false } } }
    var change: AgentChanges
    var tags: String
    var ask: Bool
    var compare: Bool

    /// An organizer sees names only whatever this says, so that's what it shows.
    init(_ p: AgentPolicy, organizer: Bool) {
        see = organizer ? .names : p.contents
        change = p.changes
        tags = p.tags.joined(separator: ", ")
        ask = p.ask
        compare = p.compare && see == .names
    }

    /// A new grant's starting point: secrets used, never shown, nothing changed.
    static func start(organizer: Bool) -> Draft {
        Draft(AgentPolicy(contents: .use, changes: .none, tags: [], ask: false, compare: false), organizer: organizer)
    }

    var policy: AgentPolicy {
        AgentPolicy(contents: see, changes: change, tags: tags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty },
                    ask: ask, compare: compare && see == .names)
    }
}

/// Can see, Can change, tags, Ask me first and Let it compare values: rows of a form section.
struct AccessFields: View {
    @Binding var d: Draft
    let organizer: Bool

    var body: some View {
        Picker(selection: $d.see) {
            Text("Names only").tag(AgentContents.names)
            Text("Use without seeing").tag(AgentContents.use)
            Text("See").tag(AgentContents.see)
        } label: {
            Text("Can see")
            Text(seeHelp)
        }
        .disabled(organizer)
        Picker(selection: $d.change) {
            Text("Nothing").tag(AgentChanges.none)
            Text("Add new items").tag(AgentChanges.add)
            Text("Edit").tag(AgentChanges.edit)
            Text("Edit and delete").tag(AgentChanges.delete)
        } label: {
            Text("Can change")
            Text(changeHelp)
        }
        #if os(iOS)
        // iOS shows a form's text field without its title: it goes above once something's typed.
        VStack(alignment: .leading, spacing: 2) {
            if !d.tags.isEmpty { Text("Only items tagged (optional)").font(.caption).foregroundStyle(Palette.muted) }
            TagField(t("Only items tagged (optional)"), text: $d.tags)
        }
        #else
        TagField(t("Only items tagged (optional)"), text: $d.tags)
        #endif
        Toggle(isOn: $d.ask) {
            Text("Ask me first")
            Text("Each time it starts, it waits for you to allow it in your Inbox")
        }
        Toggle(isOn: $d.compare) {
            Text("Let it compare values")
            Text("With names only, it sees fingerprints instead of values. It can tell which items share a password, never what it is.")
        }
        .disabled(d.see != .names)
    }

    private var seeHelp: String {
        switch d.see {
        case .names: return t("Titles, usernames, websites, tags and field names")
        case .use: return t("Secrets go into commands, never shown to it")
        case .see: return t("Everything, as someone who can view")
        }
    }

    private var changeHelp: String {
        switch d.change {
        case .none: return t("It can't change the vault")
        case .add: return t("Never changes or deletes an item")
        case .edit: return t("Changes and merges items, deletes none (merged copies go to Archive)")
        case .delete: return t("Deleted items go to Recently Deleted")
        }
    }
}

/// When it expires: `current` first ("Until …", tag -1) when it has one, then the usual, in seconds from now.
struct ExpiryPicker: View {
    @Binding var expiry: Int
    var current: UInt64?

    var body: some View {
        Picker("Expires", selection: $expiry) {
            if let current { Text(t("Until {date}", ["date": date(seconds: current)])).tag(-1) }
            Text("Never").tag(0)
            Text("In a day").tag(86_400)
            Text("In a week").tag(604_800)
            Text("In 30 days").tag(2_592_000)
        }
    }
}

/// An `ExpiryPicker`'s choice as Unix seconds.
func expiresAt(_ expiry: Int, current: UInt64? = nil) -> UInt64? {
    expiry < 0 ? current : expiry == 0 ? nil : UInt64(Date().timeIntervalSince1970) + UInt64(expiry)
}

/// Each vault with a switch (on: given), then each one given with what it may do there.
struct VaultChecklist: View {
    let vaults: [VaultInfo]
    @Binding var grants: [String: Draft]
    let organizer: Bool

    var body: some View {
        Section {
            ForEach(vaults, id: \.id) { v in
                Toggle(vaultName(v.name), isOn: Binding(get: { grants[v.id] != nil }, set: { grants[v.id] = $0 ? .start(organizer: organizer) : nil }))
            }
        } header: {
            Text("Vaults")
        } footer: {
            Text("Tick the vaults it may use, then choose what it may do in each.")
        }
        ForEach(vaults.filter { grants[$0.id] != nil }, id: \.id) { v in
            Section(vaultName(v.name)) {
                AccessFields(d: Binding(get: { grants[v.id] ?? .start(organizer: organizer) }, set: { grants[v.id] = $0 }), organizer: organizer)
            }
        }
    }
}

/// The ticked vaults, in the list's order.
func granted(_ vaults: [VaultInfo], _ grants: [String: Draft]) -> [VaultGrant] {
    vaults.compactMap { v in grants[v.id].map { VaultGrant(vaultId: v.id, policy: $0.policy) } }
}

/// What enforces what (DESIGN "Agents"), in short paragraphs.
struct Enforced: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Keys and the server enforce which vaults it's in, what it may change, Add new items only, and Ask me first.")
            Text("What it may see, comparing values and tag limits hold only in Plaintext's own tools. Its key opens each whole vault, so code of its own could read everything there.")
            Text("With code of its own, an agent that may change a vault could also make items vanish from it, as anyone who may change it can.")
        }
    }
}

/// Name → the vaults it may use, each with its access → expiry → the key, shown once.
struct NewAgent: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let account: String
    @State private var name = ""
    @State private var grants: [String: Draft] = [:]
    @State private var expiry = 0
    @State private var key: String?
    /// Every vault it was given is names only: it's shown how to run it with nothing but the MCP server.
    @State private var blind = false
    /// The agent was made, but giving it a vault failed.
    @State private var warning: String?
    @State private var busy = false
    @State private var error: String?

    private var server: String { model.account(account)?.server ?? "" }
    private var shareable: [VaultInfo] { model.shareable(account) }

    var body: some View {
        NavigationStack {
            Form {
                if let key {
                    Section {
                        Text(key).font(.callout.monospaced())
                        Button { model.copy(key, what: t("Agent key")) } label: { Label("Copy", systemImage: "doc.on.doc") }
                        if let warning { Note(text: warning) }
                    } header: {
                        Text("Agent key")
                    } footer: {
                        Text(t("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {name}.", ["name": name.lowercased()]))
                    }
                    Section("Use it") {
                        if blind {
                            Text(verbatim: "export PLAINTEXT_SERVER=\(server)\nexport PLAINTEXT_AGENT_KEY=…\nclaude -p \"Tidy up my vaults\" --tools \"\" \\\n  --strict-mcp-config --allowedTools mcp__plaintext \\\n  --mcp-config '{\"mcpServers\":{\"plaintext\":{\"command\":\"plaintext\",\"args\":[\"mcp\"]}}}'")
                                .font(.caption.monospaced()).textSelection(.enabled)
                            Text("It sees names only, so give the assistant only the Plaintext MCP server (command plaintext, argument mcp, with the first two variables), as above.\n\nGive it no shell or file access: with a shell it could use the key to read contents.")
                                .font(.caption).foregroundStyle(Palette.muted)
                        } else {
                            Text(verbatim: "PLAINTEXT_SERVER=\(server) PLAINTEXT_AGENT_KEY=… API_TOKEN=\"pt://Vault/Item/password\" plaintext run -- ./deploy.sh")
                                .font(.caption.monospaced()).textSelection(.enabled)
                            Text("For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables.")
                                .font(.caption).foregroundStyle(Palette.muted)
                        }
                    }
                } else {
                    Section("Name") {
                        TextField("deploy-bot", text: $name).plainInput()
                    }
                    if shareable.isEmpty {
                        Section("Vaults") { Text(noShareableVault).foregroundStyle(Palette.muted) }
                    } else {
                        VaultChecklist(vaults: shareable, grants: $grants, organizer: false)
                    }
                    Section {
                        ExpiryPicker(expiry: $expiry)
                    } footer: {
                        Enforced()
                    }
                    if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                }
            }
            .formStyle(.grouped)
            .revealsTags()
            .navigationTitle("New agent")
            .inlineTitle()
            .toolbar {
                // Not while creating: the agent's key shows only once, here.
                ToolbarItem(placement: .cancellationAction) { Button(key == nil ? t("Cancel") : t("Done")) { dismiss() }.disabled(busy) }
                if key == nil {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(action: create) { Busy(busy, t("Creating"), small: true) { Text("Create") } }.disabled(busy || !validUsername(username: name.lowercased()) || granted(shareable, grants).isEmpty)
                    }
                }
            }
        }
        .staysOpen(key != nil || busy)
        #if os(macOS)
        .frame(width: 540, height: 680)
        #endif
    }

    private func create() {
        let (n, vaults) = (name, granted(shareable, grants))
        let exp = expiresAt(expiry)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let made = try await model.call { try $0.createAgentWith(account: account, name: n, vaults: vaults, expires: exp) }
                blind = vaults.allSatisfy { $0.policy.contents == .names }
                key = made.key
                // In this sheet: the banner behind it would be gone before the key is put away.
                warning = made.warning.map { t($0) }
                model.reload()
            } catch { self.error = errorText(error) }
        }
    }
}

/// An agent's access to a vault, to change.
struct Changing: Identifiable {
    let account: String
    let agent: String
    let organizer: Bool
    let access: AgentAccess
    var id: String { "\(account)/\(agent)/\(access.vaultId)" }
}

/// Change what an agent may do in one vault, or take the vault away.
struct ChangeAccess: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let c: Changing
    @State private var d: Draft
    @State private var expiry: Int
    @State private var taking = false
    @State private var busy = false
    @State private var error: String?

    init(c: Changing) {
        self.c = c
        _d = State(initialValue: Draft(c.access.policy, organizer: c.organizer))
        _expiry = State(initialValue: c.access.expires == nil ? 0 : -1)
    }

    private var vault: String { vaultName(c.access.vaultName) }
    private var changed: Bool { d.policy != Draft(c.access.policy, organizer: c.organizer).policy || expiry != (c.access.expires == nil ? 0 : -1) }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    AccessFields(d: $d, organizer: c.organizer)
                    ExpiryPicker(expiry: $expiry, current: c.access.expires)
                } footer: {
                    Text("Taking away all its changes gives the vault a new key, as when someone is removed.")
                }
                Section {
                    Button(t("Take {vault} away", ["vault": vault]), role: .destructive) { taking = true }
                        .disabled(busy)
                        .confirmationDialog(t("Take {vault} away from {name}?", ["vault": vault, "name": c.agent]), isPresented: $taking, titleVisibility: .visible) {
                            Button("Take away", role: .destructive) { run { [c] in try $0.revoke(account: c.account, vault: c.access.vaultId, username: c.agent) } }
                        } message: {
                            Text("The vault gets a new key, so its key can't open anything added from now on.")
                        }
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .revealsTags()
            .navigationTitle(t("{name} in {vault}", ["name": c.agent, "vault": vault]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button {
                        let (p, exp) = (d.policy, expiresAt(expiry, current: c.access.expires))
                        run { [c] in try $0.setAgentAccess(account: c.account, vault: c.access.vaultId, name: c.agent, policy: p, expires: exp) }
                    } label: {
                        Busy(busy, t("Saving"), small: true) { Text("Save") }
                    }
                    .disabled(busy || !changed)
                }
            }
        }
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 500, height: 560)
        #endif
    }

    private func run(_ work: @escaping (PlaintextApp) throws -> Void) {
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call(work)
                model.reload()
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// An agent and the vaults it could be given.
struct Giving: Identifiable {
    let account: String
    let agent: String
    let organizer: Bool
    let vaults: [VaultInfo]
    var id: String { "\(account)/\(agent)" }
}

/// More vaults for an agent: the same checklist as New agent's.
struct GiveAccess: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let g: Giving
    @State private var grants: [String: Draft] = [:]
    @State private var expiry = 0
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                VaultChecklist(vaults: g.vaults, grants: $grants, organizer: g.organizer)
                Section { ExpiryPicker(expiry: $expiry) }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle(t("More vaults for {name}", ["name": g.agent]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(action: give) { Busy(busy, t("Giving access"), small: true) { Text("Give access") } }.disabled(busy || granted(g.vaults, grants).isEmpty)
                }
            }
        }
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 520, height: 640)
        #endif
    }

    private func give() {
        let (list, exp, g) = (granted(g.vaults, grants), expiresAt(expiry), g)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { app in
                    for x in list { try app.setAgentAccess(account: g.account, vault: x.vaultId, name: g.agent, policy: x.policy, expires: exp) }
                }
                model.reload()
                dismiss()
            } catch {
                // The vaults before the one that failed were given.
                model.reload()
                self.error = errorText(error)
            }
        }
    }
}
