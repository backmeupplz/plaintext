import SwiftUI

struct InboxView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let empty = model.accounts.allSatisfy { (model.inbox[$0.id] ?? []).isEmpty && (model.approvals[$0.id] ?? []).isEmpty }
        Group {
            if empty {
                VStack(spacing: 12) {
                    Image(systemName: "tray").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
                    Text("Items people send you and your agents’ requests show up here.").multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 300)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Palette.bg)
            } else {
                List {
                    ForEach(model.accounts, id: \.id) { a in
                        let entries = model.inbox[a.id] ?? []
                        let waiting = model.approvals[a.id] ?? []
                        if !entries.isEmpty || !waiting.isEmpty {
                            Section(model.accounts.count > 1 ? accountLabel(a) : "") {
                                ForEach(waiting, id: \.id) { ApprovalCard(account: a.id, x: $0).listRowBackground(Palette.surface) }
                                // By message id, so a row's busy state stays with its message when a sync reshapes the list
                                // (unreadable ones have none, and no actions either).
                                ForEach(entries.enumerated().map { ($0.element.id.isEmpty ? "#\($0.offset)" : $0.element.id, $0.element) }, id: \.0) { _, e in
                                    InboxRow(account: a.id, entry: e).listRowBackground(Palette.surface)
                                }
                            }
                        }
                    }
                }
                .scrollContentBackground(.hidden)
                .background(Palette.bg)
            }
        }
        .navigationTitle("Inbox")
        .refreshable { await model.syncAll(quiet: false) }
        #if os(iOS)
        .task(id: model.inboxCount) { if await AppBadge.ask(model.inboxCount) { model.updateBadge() } }
        #endif
    }
}

/// One of your agents' sessions waiting to be let into a vault that asks you first: Allow (for up to 12 hours, while
/// that session lasts) or Turn down (for that session).
struct ApprovalCard: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let x: AgentApproval
    /// Answering, in the model: a card rebuilt meanwhile (the Inbox left and opened again) can't answer twice.
    private var busy: Bool { model.working["approval/\(account)/\(x.id)"] != nil }

    /// Nil: it didn't say which vault.
    private var vault: String? { x.vaultName.isEmpty ? nil : vaultName(x.vaultName) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: "cpu").foregroundStyle(Palette.muted)
                Text(x.agent).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.fg).lineLimit(1)
                Text("your agent").font(.caption).foregroundStyle(Palette.muted)
                Spacer()
                if busy { Waiting() } else { Text(date(seconds: x.asked)).font(.caption).foregroundStyle(Palette.muted) }
            }
            Text(vault.map { t("A new session of {name} wants to open {vault} and checks with you first. Allow it only if you just started it, or expected it to run now.", ["name": x.agent, "vault": $0]) }
                ?? t("A new session of {name} wants to open a vault and checks with you first. Allow it only if you just started it, or expected it to run now.", ["name": x.agent]))
                .foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
            if !x.session.isEmpty {
                Text(t("Session {code}: the agent shows the same code where it waits.", ["code": x.session]))
                    .font(.caption).foregroundStyle(Palette.muted).textSelection(.enabled)
            }
            HStack(spacing: 16) {
                Button("Allow") { answer(true) }.buttonStyle(.borderedProminent)
                Button("Turn down", role: .destructive) { answer(false) }.buttonStyle(.borderless).foregroundStyle(Palette.danger)
                Spacer()
            }
            // Each button on its own: a tap elsewhere on the card mustn't allow the session.
            .buttonStyle(.borderless)
            .font(.subheadline)
        }
        .padding(.vertical, 6)
        .disabled(busy)
    }

    private func answer(_ allow: Bool) {
        let key = "approval/\(account)/\(x.id)"
        guard model.working[key] == nil else { return }
        model.working[key] = ""
        let (account, id, agent, vault) = (account, x.id, x.agent, vault)
        Task {
            defer { model.working[key] = nil }
            do {
                var answered = true
                do {
                    try await model.call { try $0.answerApproval(account: account, id: id, allow: allow) }
                } catch {
                    // Refused because it's gone meanwhile (the session ended, or it asked again): read again, it isn't
                    // there, so it's off the Inbox all the same. Any other failure shows.
                    if case PlaintextError.Network = error { throw error }
                    if case PlaintextError.Locked = error { throw error }
                    guard let now = try? await model.call({ try $0.approvals(account: account) }), !now.contains(where: { $0.id == id }) else { throw error }
                    answered = false
                }
                model.dropApproval(account, id, answered: answered)
                // Locked meanwhile: no names over the lock screen.
                if model.locked { return }
                model.flash(!answered ? t("{name}'s session isn't waiting any more", ["name": agent])
                    : !allow ? t("Turned down {name}'s session", ["name": agent])
                    : vault.map { t("{name} can open {vault} in this session", ["name": agent, "vault": $0]) } ?? t("{name} can open a vault in this session", ["name": agent]))
            } catch { model.show(error) }
        }
    }
}

struct InboxRow: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let entry: InboxEntry
    @State private var granting = false
    @State private var sendingItem = false
    @State private var busy = false
    @State private var joining = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: entry.fromAgentOfMine ? "cpu" : "person.crop.circle").foregroundStyle(Palette.muted)
                Text(entry.from).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.fg)
                if entry.verified { Image(systemName: "checkmark.seal.fill").font(.caption).foregroundStyle(Palette.accent).accessibilityLabel("Verified") }
                if entry.fromAgentOfMine { Text("your agent").font(.caption).foregroundStyle(Palette.muted) }
                Spacer()
                if busy { Waiting() } else if let e = entry.expires { Text(t("until {date}", ["date": date(seconds: e)])).font(.caption).foregroundStyle(Palette.muted) }
            }
            switch entry.content {
            case .item(let item):
                HStack(spacing: 12) {
                    ItemTile(title: item.title, brand: itemBrand(title: item.title, urls: item.urls, kind: item.kind, sections: item.sections), size: 36)
                    VStack(alignment: .leading) {
                        Text(itemTitle: item.title).foregroundStyle(Palette.fg)
                        Text(kindName(item.kind)).font(.caption).foregroundStyle(Palette.muted)
                    }
                }
                HStack {
                    Menu("Save to vault") {
                        ForEach(model.vaults.filter { $0.accountId == account && $0.role != nil && $0.role != .reader }, id: \.key) { v in
                            Button(vaultName(v.name)) { save(into: v.id) }
                        }
                    }
                    .fixedSize()
                    Spacer()
                    Button("Dismiss", role: .destructive, action: dismissMessage)
                }
                .buttonStyle(.borderless)
            case .request(let text):
                Text(text).foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 16) {
                    // Only your own agents ask for access; from anyone else it's a lure.
                    if entry.fromAgentOfMine {
                        Button("Give access to a vault…") { granting = true }
                        Button("Send an item…") { sendingItem = true }
                    }
                    Spacer()
                    Button("Dismiss", role: .destructive, action: dismissMessage)
                }
                .buttonStyle(.borderless)
                .font(.subheadline)
            case .teamInvite(let name):
                Text(t("{owner}’s team {team} invites you.", ["owner": entry.from, "team": name])).foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 16) {
                    Button("Join") { joining = true }.buttonStyle(.borderedProminent)
                    Button("Decline", role: .destructive) { answer(t("Declined {owner}’s team {team}.", ["owner": entry.from, "team": name])) { try $0.declineTeam(account: account, team: entry.id) } }
                        .foregroundStyle(Palette.danger)
                    Spacer()
                }
                // Each button on its own: a tap elsewhere on the row mustn't join.
                .buttonStyle(.borderless)
                .font(.subheadline)
                .confirmationDialog(t("Join {owner}'s team {team}?", ["owner": entry.from, "team": name]), isPresented: $joining, titleVisibility: .visible) {
                    Button("Join") { answer(t("You’re in {owner}’s team {team} now.", ["owner": entry.from, "team": name])) { try $0.joinTeam(account: account, team: entry.id) } }
                } message: {
                    Text("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.")
                }
            case .unreadable(let reason):
                Note(text: t(reason))
            }
        }
        .padding(.vertical, 6)
        .disabled(busy)
        .confirmationDialog(t("Give {name} access to", ["name": entry.from]), isPresented: $granting) {
            ForEach(offered, id: \.key) { v in
                Button(t("{name} (can view)", ["name": vaultName(v.name)])) { grant(v.id) }
            }
        } message: {
            if shareable.isEmpty { Text(noShareableVault) } else if offered.isEmpty { Text(alreadyInAll(entry.from)) }
        }
        .sheet(isPresented: $sendingItem) { PickItemSheet(account: account, to: entry.from) }
    }

    private func save(into vault: String) {
        run {
            _ = try await model.call { try $0.saveFromInbox(account: account, message: entry.id, vault: vault) }
            drop()
            await model.syncAll()
            model.flash(t("Saved"))
        }
    }

    /// Never Personal: it holds this account's own login.
    private var shareable: [VaultInfo] { model.shareable(account) }
    /// Not the ones it's in already: giving it view access there would lower a writer and replace the vault key.
    private var offered: [VaultInfo] { shareable.filter { !$0.withAccess.contains(entry.from) } }

    private func grant(_ vault: String) {
        run {
            // Only adds: refused when another device gave it access since this one synced, which then shows.
            do { try await model.call { try $0.addMember(account: account, vault: vault, username: entry.from, role: .reader) } } catch { model.reload(); throw error }
            try await model.call { try $0.dismissMessage(account: account, message: entry.id) }
            drop()
            await model.syncAll()
            model.flash(t("{name} can view it now", ["name": entry.from]))
        }
    }

    /// Join or decline a team's invite.
    private func answer(_ done: String, _ work: @escaping @Sendable (PlaintextApp) throws -> Void) {
        run {
            // Refused, it may be gone: the sync finds out.
            do { try await model.call(work) } catch { Task { await model.syncAll() }; throw error }
            drop()
            await model.syncAll()
            model.flash(done)
        }
    }

    private func dismissMessage() {
        run {
            try await model.call { try $0.dismissMessage(account: account, message: entry.id) }
            drop()
            await model.syncAll()
        }
    }

    private func drop() { model.dropInbox(account, entry.id) }

    /// One answer at a time: a second tap mustn't save the item twice.
    private func run(_ work: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do { try await work() } catch { model.show(error) }
        }
    }
}

/// Pick one item of an account to send someone.
struct PickItemSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let account: String
    let to: String
    @State private var query = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        // Read again after each sync (the items come from Rust, which the model doesn't watch).
        let _ = model.reloads
        NavigationStack {
            List(model.core.items(account: account, vault: nil, query: query, archived: false), id: \.key) { s in
                Button { send(s) } label: { ItemRow(item: s) }
                .buttonStyle(.plain)
            }
            .disabled(busy)
            .overlay { if busy { Pending() } }
            // Here, not on the banner, which this sheet covers.
            .safeAreaInset(edge: .bottom) {
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger).padding().frame(maxWidth: .infinity, alignment: .leading).background(Palette.bg) }
            }
            .searchable(text: $query)
            .navigationTitle(t("Send to {name}", ["name": to]))
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) } }
        }
        // Not mid-send: its outcome needs this sheet to show in.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 420, height: 480)
        #endif
    }

    private func send(_ s: ItemSummary) {
        guard !busy else { return }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { try $0.sendItem(account: account, vault: s.vaultId, id: s.id, to: to, expires: nil) }
                model.flash(t("Sent {title} to {name}", ["title": s.title, "name": to]))
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}
