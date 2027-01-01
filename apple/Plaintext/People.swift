import Combine
import SwiftUI

/// A payment link (*Subscribe*, *Pay for N seats*, *Manage subscription*) the app may show: an `https://` one, and
/// only where paying outside the app is allowed (`linkOut`: `mayLinkOut`).
func outsideLink(_ link: String?, linkOut: Bool) -> URL? {
    guard linkOut, let link, link.hasPrefix("https://") else { return nil }
    return URL(string: link)
}

/// Changing the seats of a team your own subscription pays for charges or credits the card at once: that's offered
/// only where paying outside the app is allowed. Otherwise it only changes what *Pay for N seats* sells.
func offersSeats(_ t: TeamInfo, linkOut: Bool) -> Bool { linkOut || !(t.paid && t.bought) }

private let leaving = t("They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.")

/// "Dec 29, 2026": the team's times are seconds since 1970.
func day(_ seconds: UInt64) -> String {
    Date(timeIntervalSince1970: Double(seconds)).formatted(date: .abbreviated, time: .omitted)
}

/// `s`, from t() with its `{team}` left in, with the team's name there in bold.
private func withTeam(_ s: String, team: String) -> Text {
    let p = s.components(separatedBy: "{team}")
    return p.dropFirst().reduce(Text(verbatim: p[0])) { $0 + Text(verbatim: team).bold() + Text(verbatim: $1) }
}

/// Whether *Add people* can give a seat in the team: one is free, or one more can be bought at once, which is offered
/// only where paying outside the app is allowed.
func givesSeat(_ s: Seat, linkOut: Bool) -> Bool { s == .free || s == .buy && linkOut }

/// An account's People page as read last, and what changes it, one server call at a time. The page and each person's
/// page share it.
@MainActor
final class PeopleData: ObservableObject {
    let objectWillChange = ObservableObjectPublisher()
    let account: String
    @Tracked private(set) var page: PeoplePage? = nil
    @Tracked private(set) var failed: String? = nil
    @Tracked private(set) var busy = false
    private var turn = 0

    init(account: String) { self.account = account }

    func load(_ model: AppModel) async {
        turn += 1
        let mine = turn
        do {
            let p = try await model.call { [account] in try $0.peoplePage(account: account) }
            // One asked for later is newer.
            if mine == turn { (page, failed) = (p, nil) }
        } catch { if mine == turn { failed = errorText(error) } }
    }

    /// Runs `work` with the spinner up, reads the page again, then says `done`.
    func run(_ model: AppModel, _ done: String? = nil, _ work: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                try await work()
                await load(model)
                if let done { model.flash(done) }
            } catch {
                model.show(error)
                await load(model)
            }
        }
    }
}

/// What both pages show around their `content`: the error with *Try again*, and that something loads or runs.
private struct PeopleForm<Content: View>: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject var data: PeopleData
    @ViewBuilder let content: (PeoplePage) -> Content

    var body: some View {
        Form {
            if let failed = data.failed {
                Section {
                    Text(failed).foregroundStyle(Palette.muted)
                    Button("Try again") { Task { await data.load(model) } }
                }
            } else if let page = data.page {
                content(page)
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .overlay { if data.page == nil && data.failed == nil { Loading() } else if data.busy { Pending() } }
        .inlineTitle()
        // Each time it's shown: back from someone's page or Verify too.
        .task { await data.load(model) }
    }
}

/// An account's People (UI.md "People"): *Add people*, its team and the payment, then everyone it knows, each with a
/// page of their own. Paying follows *Subscribe* under Plan: in the App Store's builds only on its US storefront.
struct PeopleView: View {
    @EnvironmentObject var model: AppModel
    @StateObject private var data: PeopleData
    /// The App Store allows a link to pay outside the app only on its US storefront.
    @State private var linkOut = false
    @State private var sheet: PeopleSheet?
    @State private var joining: TeamInviteInfo?
    @State private var taking: OpenLink?
    @State private var leavingTeam = false
    @State private var deleting = false

    /// Each with what it opened on.
    private enum PeopleSheet: Identifiable {
        case add(PeoplePage), make, seats(TeamInfo)
        var id: Int { switch self { case .add: 0; case .make: 1; case .seats: 2 } }
    }

    init(account: String) { _data = StateObject(wrappedValue: PeopleData(account: account)) }

    private var account: String { data.account }

    var body: some View {
        let team = data.page?.teams?.team
        PeopleForm(data: data) { page in
            Section {
                Button { sheet = .add(page) } label: { Label("Add people", systemImage: "person.badge.plus").frame(maxWidth: .infinity) }
                    .buttonStyle(.borderedProminent)
                    .labelStyle(.titleAndIcon) // Else a list row tints the icon like the button itself: it can't be seen.
                    .disabled(data.busy)
            } header: {
                if model.accounts.count > 1 { Text(accountLabel(model.account(account))) }
            }
            if let teams = page.teams { teamPart(teams) }
            group(t("In your team"), page.people.filter { $0.group == .team })
            group(t("Invited"), page.people.filter { $0.group == .invited }, links: page.links, team: page.teams?.team?.name)
            group(page.teams != nil ? t("Other people") : nil, page.people.filter { $0.group == .other })
            group(t("Disabled"), page.people.filter { $0.group == .disabled })
            if page.people.isEmpty && page.links.isEmpty {
                Section { Text("Nobody here yet. Add people to share your vaults with them.").foregroundStyle(Palette.muted) }
            }
            if page.teams?.team?.isOwner == true {
                Section {
                    Button(role: .destructive) { deleting = true } label: { Label("Delete team", systemImage: "trash") }.disabled(data.busy)
                }
            }
        }
        .navigationTitle("People")
        .task { linkOut = await mayLinkOut() }
        .sheet(item: $sheet, onDismiss: { Task { await data.load(model) } }) { s in
            switch s {
            case .add(let page): AddPeople(data: data, page: page, linkOut: linkOut)
            case .make: MakeTeamSheet(account: account, linkOut: linkOut)
            case .seats(let team): SeatsSheet(account: account, team: team, linkOut: linkOut)
            }
        }
        .confirmationDialog(t("Join {owner}'s team {team}?", ["owner": joining?.owner ?? "", "team": joining?.name ?? ""]), isPresented: Binding(get: { joining != nil }, set: { if !$0 { joining = nil } }), titleVisibility: .visible, presenting: joining) { i in
            Button("Join") {
                data.run(model, t("You’re in {owner}’s team {team} now.", ["owner": i.owner, "team": i.name])) {
                    try await answer(i) { [account] in try $0.joinTeam(account: account, team: i.team) }
                    // Joining synced: the plan is the team's now.
                    model.reload()
                }
            }
        } message: { _ in
            Text("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.")
        }
        .confirmationDialog("Take this invite link back?", isPresented: Binding(get: { taking != nil }, set: { if !$0 { taking = nil } }), titleVisibility: .visible, presenting: taking) { l in
            Button("Take back", role: .destructive) {
                data.run(model, t("Took the invite link back.")) { try await model.call { [account] in try $0.takeBackInvite(account: account, id: l.id) } }
            }
        } message: { _ in
            Text("Nobody can sign up with it any more.")
        }
        .confirmationDialog(t("Leave {owner}'s team {team}?", ["owner": team?.owner ?? "", "team": team?.name ?? ""]), isPresented: $leavingTeam, titleVisibility: .visible) {
            Button("Leave team", role: .destructive) {
                data.run(model, t("You’ve left {team}.", ["team": team?.name ?? ""])) { try await model.call { [account] in try $0.leaveTeam(account: account) } }
            }
        } message: {
            Text(t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.")
                + (team?.bought == true ? " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.") : ""))
        }
        .confirmationDialog(t("Delete {team}?", ["team": team?.name ?? ""]), isPresented: $deleting, titleVisibility: .visible) {
            Button("Delete team", role: .destructive) {
                data.run(model, t("{team} is deleted.", ["team": team?.name ?? ""])) { try await model.call { [account] in try $0.deleteTeam(account: account) } }
            }
        } message: {
            Text("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change.")
        }
    }

    // MARK: People

    @ViewBuilder private func group(_ title: String?, _ people: [PersonRow], links: [OpenLink] = [], team: String? = nil) -> some View {
        if !people.isEmpty || !links.isEmpty {
            Section {
                ForEach(people, id: \.username) { p in
                    NavigationLink { PersonView(data: data, name: p.username).leavesWithPage().id(p.username) } label: {
                        HStack(spacing: 12) {
                            Circle().fill(Palette.code).frame(width: 36, height: 36)
                                .overlay {
                                    if p.isAgent { Image(systemName: "key").font(.subheadline).foregroundStyle(Palette.muted) }
                                    else { Text(p.username.prefix(1).uppercased()).font(.headline).foregroundStyle(Palette.muted) }
                                }
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(p.username).foregroundStyle(Palette.fg)
                                let about = aboutPerson(p, full: false)
                                if !about.isEmpty { Text(about).font(.subheadline).foregroundStyle(Palette.muted) }
                            }
                            Spacer(minLength: 0)
                            if !p.isAgent && !p.disabled {
                                if p.verified {
                                    Image(systemName: "checkmark.seal.fill").foregroundStyle(Palette.accent).accessibilityLabel("Verified")
                                } else {
                                    Text("Not verified yet").font(.subheadline).foregroundStyle(Palette.warn)
                                }
                            }
                        }
                    }
                }
                ForEach(links, id: \.id) { linkRow($0, team: team) }
            } header: {
                if let title { Text(title) }
            }
        }
    }

    /// An invite link nobody has used yet: until when it works and what it gives, with *Copy link* and *Take back*.
    private func linkRow(_ l: OpenLink, team: String?) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Circle().fill(Palette.code).frame(width: 36, height: 36)
                .overlay { Image(systemName: "link").font(.subheadline).foregroundStyle(Palette.muted) }
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Invite link").foregroundStyle(Palette.fg)
                Text(aboutLink(l, team: team)).font(.subheadline).foregroundStyle(Palette.muted)
                HStack(spacing: 20) {
                    if let link = l.link { Button("Copy link") { model.copy(link, what: t("Invite")) }.accessibilityHint(aboutLink(l, team: team)) }
                    Button("Take back", role: .destructive) { taking = l }.foregroundStyle(Palette.danger).disabled(data.busy).accessibilityHint(aboutLink(l, team: team))
                }
                // Each button on its own: a tap elsewhere on the row does nothing.
                .buttonStyle(.borderless)
                .font(.subheadline)
                .padding(.top, 6)
            }
        }
    }

    // MARK: The team

    /// Join or decline a team's invite, which is off the Inbox then too. Refused, it may be gone: the sync finds out.
    private func answer(_ i: TeamInviteInfo, _ work: @escaping @Sendable (PlaintextApp) throws -> Void) async throws {
        do { try await model.call(work) } catch { Task { await model.syncAll() }; throw error }
        model.dropInbox(account, i.team)
    }

    @ViewBuilder private func teamPart(_ s: TeamState) -> some View {
        ForEach(s.invites, id: \.team) { invite($0) }
        if let team = s.team {
            if team.isOwner { owner(team) } else { member(team) }
        } else if s.invites.isEmpty {
            Section("Team") {
                Text("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items.")
                    .foregroundStyle(Palette.muted)
                Button { sheet = .make } label: { Label("Make a team", systemImage: "person.2") }
            }
        }
    }

    private func invite(_ i: TeamInviteInfo) -> some View {
        Section("Team") {
            withTeam(t("{owner}’s team {team} invites you.", ["owner": i.owner]), team: i.name)
            Button { joining = i } label: { Label("Join", systemImage: "person.2") }.disabled(data.busy)
            Button("Decline") {
                data.run(model, t("Declined {owner}’s team {team}.", ["owner": i.owner, "team": i.name])) {
                    try await answer(i) { [account] in try $0.declineTeam(account: account, team: i.team) }
                }
            }
            .disabled(data.busy)
        }
    }

    @ViewBuilder private func member(_ team: TeamInfo) -> some View {
        let v = ["owner": team.owner, "date": team.until.map(day) ?? ""]
        Section("Team") {
            withTeam(team.until == nil ? t("You’re in {owner}’s team {team}, not paid for yet.", v) : team.paid ? t("You’re in {owner}’s team {team}, paid until {date}.", v)
                : t("You’re in {owner}’s team {team}, its payment ran out on {date}.", v), team: team.name)
            // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
            manageLink(team)
            Button(role: .destructive) { leavingTeam = true } label: { Label("Leave team", systemImage: "rectangle.portrait.and.arrow.right") }
                .disabled(data.busy)
        }
    }

    @ViewBuilder private func owner(_ team: TeamInfo) -> some View {
        let seats = t("{n} seats paid for", n: Int(team.seats)) + (team.asked != team.seats ? " " + t("({count} asked for)", ["count": team.asked]) : "")
        let v = ["seats": seats, "date": team.until.map(day) ?? ""]
        Section("Team") {
            withTeam(team.until == nil ? t("{team}: {seats}, not paid for yet.", v) : team.paid ? t("{team}: {seats}, paid until {date}.", v)
                : t("{team}: {seats}, its payment ran out on {date}.", v), team: team.name)
            // The price only where the App Store allows buying outside the app.
            Text(linkOut ? t("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.") : t("You count as one.")).foregroundStyle(Palette.muted)
            if team.until == nil { Text("Once it’s paid for, invite the people it pays for.").foregroundStyle(Palette.muted) }
            if let url = outsideLink(team.checkout, linkOut: linkOut) {
                Link(destination: url) { Label(t("Pay for {n} seats at {host}", n: Int(team.asked), ["host": url.host() ?? ""]), systemImage: "creditcard") }
            }
            manageLink(team)
            if offersSeats(team, linkOut: linkOut) {
                Button { sheet = .seats(team) } label: { Label("Seats", systemImage: "person.3") }.disabled(data.busy)
            }
        }
    }

    /// *Manage subscription* (Stripe's portal), for whoever bought the team's subscription, owner or not.
    @ViewBuilder private func manageLink(_ team: TeamInfo) -> some View {
        if let url = outsideLink(team.manage, linkOut: linkOut) {
            Link(destination: url) { Label(t("Manage subscription at {host}", ["host": url.host() ?? ""]), systemImage: "creditcard") }
        }
    }
}

/// What someone is, in a line: on their page (`full`) with where they stand, which the list's headings say, and in the
/// list with how many vaults they're in.
private func aboutPerson(_ p: PersonRow, full: Bool) -> String {
    let n = p.vaults.filter { $0.role != nil }.count
    var said: [String] = []
    if p.isAgent { said.append(t("agent of {name}", ["name": p.owner ?? ""])) }
    if p.admin { said.append(t("admin")) }
    if full && p.disabled { said.append(t("disabled")) }
    if full && p.group == .invited { said.append(t("Invited")) }
    if let m = p.member {
        if full { said.append(t("joined {date}", ["date": day(m.joined)])) }
        said.append(m.lastActive.map { t("last signed in {date}", ["date": day($0)]) } ?? t("never signed in"))
        if !m.covered { said.append(t("No seat")) }
    }
    if !full && !p.isAgent && n > 0 { said.append(t("{n} vaults", n: n)) }
    let s = said.joined(separator: " · ")
    return s.prefix(1).uppercased() + s.dropFirst()
}

/// What an invite link nobody has used gives, in a line: until when it works, a seat in `team`, and the vaults.
private func aboutLink(_ l: OpenLink, team: String?) -> String {
    var said = [t("until {date}", ["date": day(l.expires)])]
    if l.team, let team { said.append(t("a seat in {team}", ["team": team])) }
    if !l.vaults.isEmpty { said.append(l.vaults.map { vaultName($0) }.joined(separator: ", ")) }
    let s = said.joined(separator: " · ")
    return s.prefix(1).uppercased() + s.dropFirst()
}

/// Someone's page: every vault they're in with their role there, and what you can do about them.
private struct PersonView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var data: PeopleData
    let name: String
    @State private var sheet: PersonSheet?
    @State private var removing: PersonVault?
    @State private var disabling = false

    /// Each with what it opened on: someone removed from the team may be off the page before it's done with their vaults.
    private enum PersonSheet: Identifiable {
        case share(PeoplePage, PersonRow), handOver(TeamInfo), remove([(id: String, name: String)]), delete(agent: Bool)
        var id: Int { switch self { case .share: 0; case .handOver: 1; case .remove: 2; case .delete: 3 } }
    }

    private var account: String { data.account }
    private var person: PersonRow? { data.page?.people.first { $0.username == name } }

    var body: some View {
        let gone = data.page != nil && person == nil
        PeopleForm(data: data) { page in
            if let p = person {
                if p.isAgent { Section { Text(aboutPerson(p, full: true)).foregroundStyle(Palette.muted) } } else { about(p); vaults(page, p) }
                if let team = page.teams?.team, team.isOwner { teamPart(team, p) }
                if page.admin { adminPart(p) }
            }
        }
        .navigationTitle(name)
        // Off the page after a change here (deleted, or out of your last vault): back to everyone. A split view's detail
        // column may not close, so it says so instead.
        .onChanged(of: gone && sheet == nil) { _, now in if now { dismiss() } }
        .overlay {
            if gone {
                Unavailable(title: t("They’re not on your People page any more."), icon: "person.slash")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Palette.bg)
            }
        }
        .sheet(item: $sheet, onDismiss: { Task { await data.load(model) } }) { s in
            switch s {
            case .share(let page, let p): AddPeople(data: data, page: page, person: p, linkOut: false)
            case .handOver(let team): OwnerSheet(account: account, team: team, name: name)
            case .remove(let vaults): RemoveSheet(account: account, username: name, vaults: vaults)
            case .delete(let agent): if let k = model.known(account) { DeleteUser(known: k, username: name, isAgent: agent) }
            }
        }
        .confirmationDialog(t("Remove {name}?", ["name": name]), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { v in
            Button(t("Remove from {vault}", ["vault": vaultName(v.name)]), role: .destructive) {
                data.run(model, t("Removed {name}", ["name": name])) {
                    try await model.call { [account, name] in try $0.revoke(account: account, vault: v.id, username: name) }
                    model.reload()
                }
            }
        } message: { _ in
            Text("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices.")
        }
        .confirmationDialog(t("Disable {name}?", ["name": name]), isPresented: $disabling, titleVisibility: .visible) {
            Button("Disable", role: .destructive) {
                data.run(model, t("Disabled {name}.", ["name": name])) { try await model.call { [account, name] in try $0.disableUser(account: account, username: name) } }
            }
        } message: {
            Text(person?.isAgent == true ? t("The agent can’t sign in any more. You can enable it again here, or delete it.")
                : t("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.") + "\n\n"
                    + t("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."))
        }
    }

    private func about(_ p: PersonRow) -> some View {
        Section {
            let about = aboutPerson(p, full: true)
            if !about.isEmpty { Text(about).foregroundStyle(Palette.muted) }
            if p.verified {
                Label("Verified", systemImage: "checkmark.seal.fill").foregroundStyle(Palette.accent)
            } else {
                Text("Verify them first if you can, so your server can’t swap their key for its own.").foregroundStyle(Palette.muted)
                NavigationLink { VerifyView(account: account, username: name) } label: { Label("Verify", systemImage: "checkmark.shield").foregroundStyle(Palette.warn) }
                    .accessibilityLabel(t("Verify {name}", ["name": name]))
            }
        }
    }

    @ViewBuilder private func vaults(_ page: PeoplePage, _ p: PersonRow) -> some View {
        let theirs = p.vaults.filter { $0.role != nil }
        Section {
            ForEach(theirs, id: \.id) { v in
                HStack(spacing: 12) {
                    Image(systemName: "folder").foregroundStyle(Palette.accent).frame(width: 28)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(vaultName(v.name)).foregroundStyle(Palette.fg)
                        let note = [v.manage ? nil : roleName(v.role), v.expires.map(ends)].compactMap { $0 }.joined(separator: " · ")
                        if !note.isEmpty { Text(note).font(.subheadline).foregroundStyle(Palette.muted) }
                    }
                    Spacer(minLength: 0)
                    if v.manage, let role = v.role {
                        RoleMenu(label: t("Access to {vault}", ["vault": vaultName(v.name)]), role: role) { change(v, $0) } remove: { removing = v }
                            .disabled(data.busy)
                    }
                }
                .swipeActions {
                    if v.manage { Button("Remove", role: .destructive) { removing = v }.disabled(data.busy) }
                }
            }
            if theirs.isEmpty { Text("You share no vault with them.").foregroundStyle(Palette.muted) }
            if !p.disabled && p.vaults.contains(where: { $0.role == nil }) {
                Button { sheet = .share(page, p) } label: { Label("Share a vault", systemImage: "person.badge.plus") }.disabled(data.busy)
            }
        } header: {
            Text("Vaults they can open")
        } footer: {
            if theirs.contains(where: \.manage) { Text("Lowering someone’s access replaces the vault key, as removing them does.") }
        }
    }

    @ViewBuilder private func teamPart(_ team: TeamInfo, _ p: PersonRow) -> some View {
        if p.member != nil || p.group == .invited {
            Section("Team") {
                if p.member != nil {
                    Button { sheet = .handOver(team) } label: { Label("Hand over the team", systemImage: "person.2") }
                    Button(role: .destructive, action: removeFromTeam) { Label("Remove from team", systemImage: "person.badge.minus") }
                } else {
                    Button("Cancel invite") {
                        data.run(model, t("{name} isn’t invited any more.", ["name": name])) { try await model.call { [account, name] in try $0.teamUninvite(account: account, username: name) } }
                    }
                }
            }
            .disabled(data.busy)
        }
    }

    /// The server admin's *Disable*, then *Enable* or *Delete*.
    private func adminPart(_ p: PersonRow) -> some View {
        Section("Account") {
            if p.disabled {
                Button("Enable") {
                    data.run(model, t("{name} can sign in again.", ["name": name])) { try await model.call { [account, name] in try $0.enableUser(account: account, username: name) } }
                }
                .accessibilityLabel(t("Enable {name}", ["name": name]))
                Button("Delete", role: .destructive) { sheet = .delete(agent: p.isAgent) }
                    .accessibilityLabel(t("Delete {name}", ["name": name]))
            } else {
                Button("Disable", role: .destructive) { disabling = true }
                    .accessibilityLabel(t("Disable {name}", ["name": name]))
            }
        }
        .disabled(data.busy)
    }

    private func ends(_ at: UInt64) -> String {
        let d = ["date": date(seconds: at)]
        return Double(at) > Date().timeIntervalSince1970 ? t("until {date}", d) : t("expired {date}", d)
    }

    private func change(_ v: PersonVault, _ role: Role) {
        guard role != v.role else { return }
        data.run(model, nowCan(name, role, v.name)) {
            // When it ends stays as it was, but an owner's access never does.
            try await model.call { [account, name] in try $0.shareVault(account: account, vault: v.id, username: name, role: role, expires: role == .owner ? nil : v.expires) }
            model.reload()
        }
    }

    /// The vaults you own that list them come first: the dialog offers to take them out of those too.
    private func removeFromTeam() {
        data.run(model) {
            let ids = try await model.call { [account, name] in try $0.teamVaults(account: account, username: name) }
            sheet = .remove(ids.map { id in (id, model.vault(account: account, id: id).flatMap { $0.name.isEmpty ? nil : $0.name } ?? t("Unnamed vault")) })
        }
    }
}

/// *Add people*: by username or with an invite link, the vaults to share with them at once, and a seat in your team,
/// buying one when none is free. With `person` (someone's page), only vaults for them.
private struct AddPeople: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let data: PeopleData
    /// As it was when this opened, so a try after one that bought the seat asks for the same number, not one more.
    let page: PeoplePage
    var person: PersonRow?
    let linkOut: Bool
    @State private var byLink = false
    @State private var username = ""
    @State private var found: FoundPerson?
    @State private var seat = true
    @State private var picks: [String: Role] = [:]
    @State private var finding = false
    @State private var busy = false
    @State private var error: String?
    /// The invite link, once made.
    @State private var link: String?

    private var team: TeamInfo? { person == nil ? page.teams?.team.flatMap { $0.isOwner ? $0 : nil } : nil }
    private var canSeat: Bool { team != nil && givesSeat(page.seat, linkOut: linkOut) }
    private var seated: Bool { canSeat && seat }
    private var buys: Bool { seated && page.seat == .buy }
    private var name: String? { person?.username ?? found?.name }
    /// The vaults you can share.
    private var offered: [(id: String, name: String)] {
        if let person { return person.vaults.filter { $0.role == nil }.map { ($0.id, $0.name) } }
        return model.vaults.filter { $0.accountId == data.account && $0.shareable }.map { ($0.id, $0.name) }
    }
    private var picked: [VaultPick] { offered.compactMap { v in picks[v.id].map { VaultPick(vault: v.id, role: $0) } } }
    private var ready: Bool { !busy && !finding && (byLink || name != nil && (seated || !picked.isEmpty)) }

    var body: some View {
        NavigationStack {
            Form {
                if let link { made(link) } else { form.disabled(busy) }
            }
            .formStyle(.grouped)
            .navigationTitle(person.map { t("Share with {name}", ["name": $0.username]) } ?? t("Add people"))
            .inlineTitle()
            .toolbar {
                if link == nil {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                } else {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                }
            }
        }
        // Not mid-call: whether it worked shows here. Nor once there's a link, shown only here: Done closes it.
        .staysOpen(busy || link != nil)
        #if os(macOS)
        .frame(width: 460, height: 560)
        #endif
    }

    @ViewBuilder private var form: some View {
        if person == nil {
            if page.link {
                Picker("How to add them", selection: $byLink) {
                    Text("By username").tag(false)
                    Text("With a link").tag(true)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .listRowBackground(Color.clear)
                .onChanged(of: byLink) { error = nil }
            }
            Section {
                if byLink {
                    Text("For someone new to Plaintext: they sign up with it, and the two of you are verified to each other. It works once, for 7 days.")
                        .foregroundStyle(Palette.muted)
                } else {
                    FindPerson(account: data.account, username: $username, found: $found, busy: $finding, error: $error)
                }
            }
        }
        if let team {
            Section {
                if page.seat == .unpaid {
                    Text("Once it’s paid for, invite the people it pays for.").foregroundStyle(Palette.muted)
                } else {
                    Toggle(t("Give them a seat in {team}", ["team": team.name]), isOn: Binding(get: { seated }, set: { seat = $0 })).disabled(!canSeat)
                }
            } footer: {
                if page.seat != .unpaid && !canSeat {
                    Text(linkOut ? t("No seat is free in {team}. Remove someone, cancel an invite or add seats first.", ["team": team.name])
                        : t("No seat is free in {team}. Remove someone or cancel an invite first.", ["team": team.name]))
                } else if seated {
                    Text("They join from People in their own Plaintext.")
                }
            }
        }
        if !offered.isEmpty {
            Section {
                ForEach(offered, id: \.id) { v in
                    Picker(selection: Binding(get: { picks[v.id] }, set: { picks[v.id] = $0 })) {
                        Text("No access").tag(Role?.none)
                        ForEach([Role.reader, .writer, .owner], id: \.self) { Text(roleName($0)).tag(Role?.some($0)) }
                    } label: {
                        Text(vaultName(v.name)).accessibilityLabel(t("Access to {vault}", ["vault": vaultName(v.name)]))
                    }
                    .pickerStyle(.menu)
                }
            } header: {
                Text("Vaults to share")
            } footer: {
                if byLink && !picked.isEmpty {
                    Text("They get the vaults the next time you open Plaintext after they sign up. Until then, whoever has the link can use it, so send it only to them.")
                }
            }
        }
        Section {
            if buys {
                Text("One more seat costs $0.99 a month or $3.49 a year on Plaintext Cloud. Your card is charged for it right away.").foregroundStyle(Palette.muted)
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            Button(action: add) {
                Busy(busy, small: true) {
                    Label(buys ? t("Add a seat and invite") : byLink ? t("Make an invite link") : seated ? t("Invite") : t("Share"), systemImage: byLink ? "link" : "person.badge.plus")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .labelStyle(.titleAndIcon) // As on "Add people".
            .disabled(!ready)
        }
    }

    private func made(_ link: String) -> some View {
        Section {
            QRImage(text: link).frame(maxWidth: 200).frame(maxWidth: .infinity)
            Text(link).font(.caption.monospaced()).textSelection(.enabled)
            Button { model.copy(link, what: t("Invite")) } label: { Label("Copy invite", systemImage: "doc.on.doc") }
            ShareLink(item: link) { Label("Share invite", systemImage: "square.and.arrow.up") }
        } footer: {
            Text("Send it to them yourself. They scan the code with Plaintext as they create their account, or paste it there.")
        }
    }

    private func add() {
        guard ready else { return }
        // Only `buys`, the button that says so, ever charges the card.
        let (seated, seats, vaults, to) = (seated, buys ? page.nextSeats : nil, picked, byLink ? nil : name)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                if let to {
                    try await model.call { [account = data.account] in try $0.addPerson(account: account, username: to, team: seated, seats: seats, vaults: vaults) }
                    model.flash(seated ? t("Invited {name}.", ["name": to]) : t("Shared with {name}.", ["name": to]))
                    dismiss()
                } else {
                    link = try await model.call { [account = data.account] in try $0.addByLink(account: account, team: seated, seats: seats, vaults: vaults) }
                }
            } catch {
                self.error = errorText(error)
                // What did work shows behind it.
                await data.load(model)
            }
            model.reload()
        }
    }
}

/// A sheet with a form: `content`, then `go`, which runs `run` and closes it, or shows why not.
private struct FormSheet<Content: View>: View {
    @Environment(\.dismiss) private var dismiss
    let title: String
    let go: String
    var ready = true
    let run: () async throws -> Void
    @ViewBuilder let content: () -> Content
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                content()
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle(title)
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(action: submit) { Busy(busy, small: true) { Text(go) } }.disabled(busy || !ready)
                }
            }
        }
        // Not mid-call: whether it worked shows here.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 460, height: 420)
        #endif
    }

    private func submit() {
        guard ready, !busy else { return }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await run()
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// Make a team: its name and how many people it pays for, the owner included.
private struct MakeTeamSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let linkOut: Bool
    @State private var name = ""
    @State private var seats = 2

    var body: some View {
        let n = name.trimmingCharacters(in: .whitespaces)
        FormSheet(title: t("Make a team"), go: t("Make team"), ready: !n.isEmpty) {
            try await model.call { [account, seats] in try $0.createTeam(account: account, name: n, seats: UInt32(seats)) }
        } content: {
            Section {
                TextField("Name", text: $name).onChanged(of: name) { _, v in if v.count > 64 { name = String(v.prefix(64)) } }
            } footer: {
                Text("For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items.")
            }
            Section {
                Stepper(value: $seats, in: 1...100_000) { LabeledContent("People", value: "\(seats)") }
            } footer: {
                // The price only where the App Store allows buying outside the app.
                Text(linkOut ? t("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.") : t("You count as one."))
            }
        }
    }
}

/// How many people the team pays for. Once it pays from your card, Stripe charges or credits the difference at once.
private struct SeatsSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let team: TeamInfo
    let linkOut: Bool
    @State private var seats: Int

    init(account: String, team: TeamInfo, linkOut: Bool) {
        (self.account, self.team, self.linkOut) = (account, team, linkOut)
        _seats = State(initialValue: max(Int(max(team.asked, team.seats)), team.members.count, 1))
    }

    var body: some View {
        // Shown at all, on a team your card pays for, only where paying outside the app is allowed (`offersSeats`).
        FormSheet(title: t("Seats"), go: t("Save")) {
            try await model.call { [account, seats] in try $0.setTeamSeats(account: account, seats: UInt32(seats)) }
        } content: {
            Section {
                Stepper(value: $seats, in: max(1, team.members.count)...100_000) { LabeledContent("People", value: "\(seats)") }
            } footer: {
                Text(team.paid && team.bought
                    ? t("Your card is charged or credited the difference right away. Remove someone first to go below the people in it.")
                    : linkOut ? t("What paying for the team buys. Remove someone first to go below the people in it.")
                    : t("Remove someone first to go below the people in it."))
            }
        }
    }
}

/// Hand the team to `name`, a member.
private struct OwnerSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let team: TeamInfo
    let name: String

    var body: some View {
        FormSheet(title: t("Hand over the team"), go: t("Hand over")) {
            try await model.call { [account, name] in try $0.setTeamOwner(account: account, username: name) }
            model.flash(t("{name} owns the team now.", ["name": name]))
        } content: {
            // Here, as a phone cuts a long title short.
            Text(t("Hand over the team to {name}?", ["name": name])).font(.headline)
            Text(t("They manage it from then on.") + (team.bought ? " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.") : ""))
        }
    }
}

/// Remove someone from the team, and from the vaults you own that list them (with a new key), if you like.
/// What's still to do survives a failed try: the team won't remove them twice, and each vault once.
private struct RemoveSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let username: String
    @State private var vaults: [(id: String, name: String)]
    @State private var removed = false
    @State private var also = true

    init(account: String, username: String, vaults: [(id: String, name: String)]) {
        (self.account, self.username) = (account, username)
        _vaults = State(initialValue: vaults)
    }

    var body: some View {
        FormSheet(title: t("Remove {name}?", ["name": username]), go: t("Remove")) {
            try await remove()
        } content: {
            Section {
                Text(leaving)
                if !vaults.isEmpty {
                    Toggle(t("Also remove them from {vaults} (each gets a new key)", ["vaults": vaults.map(\.name).joined(separator: ", ")]), isOn: $also)
                }
            }
        }
    }

    private func remove() async throws {
        let u = username
        if !removed {
            do {
                try await model.call { [account] in try $0.removeTeamMember(account: account, username: u) }
            } catch {
                // Out already (they left, or another device removed them): the vaults are what's left.
                let m = (error as? PlaintextError)?.message ?? ""
                guard m.contains("aren't in the team") || m.contains("aren’t in the team") else { throw error }
            }
            removed = true
        }
        guard also, !vaults.isEmpty else { return model.flash(t("{name} is out of your team.", ["name": u])) }
        defer { model.reload() }
        do {
            while let v = vaults.first {
                try await model.call { [account] in try $0.revoke(account: account, vault: v.id, username: u) }
                vaults.removeFirst()
            }
        } catch {
            throw PlaintextError.Invalid(message: t("{name} is out of your team, but still in {vaults}: {error}", ["name": u, "vaults": vaults.map(\.name).joined(separator: ", "), "error": errorText(error)]))
        }
        model.flash(t("{name} is out of your team and its vaults.", ["name": u]))
    }
}
