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

/// Account → Team (UI.md "Team"): the owner's members, seats, invites and payment; a member's team and Leave; an
/// invitee's Join and Decline. Paying follows *Subscribe* under Plan: only on the App Store's US storefront.
struct TeamView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    @State private var state: TeamState?
    @State private var failed: String?
    @State private var busy = false
    /// The App Store allows a link to pay outside the app only on its US storefront.
    @State private var linkOut = false
    @State private var sheet: TeamSheet?
    @State private var removing: Removal?
    @State private var joining: TeamInviteInfo?
    @State private var leavingTeam = false
    @State private var deleting = false
    @State private var naming = false
    @State private var vaultName = ""
    @State private var sharing: String?
    @State private var verifying: String?

    enum TeamSheet: String, Identifiable {
        case make, invite, seats, owner
        var id: Self { self }
    }

    struct Removal: Identifiable {
        let username: String
        let vaults: [(id: String, name: String)]
        var id: String { username }
    }

    private var account: String { known.id }

    var body: some View {
        Form {
            if let failed {
                Section {
                    Text(failed).foregroundStyle(Palette.muted)
                    Button("Try again") { Task { await load() } }
                }
            } else if let s = state {
                ForEach(s.invites, id: \.team) { invite($0) }
                if let t = s.team {
                    if t.isOwner { owner(t) } else { member(t) }
                } else if s.invites.isEmpty {
                    Section {
                        Text("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items.")
                            .foregroundStyle(Palette.muted)
                        Button { sheet = .make } label: { Label("Make a team", systemImage: "person.2") }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .overlay { if state == nil && failed == nil { Loading() } else if busy { Pending() } }
        .navigationTitle("Team")
        .inlineTitle()
        .task { await load() }
        .task { linkOut = await mayLinkOut() }
        .destination(item: $verifying) { VerifyView(account: account, username: $0) }
        // Back from Verify: its badge shows.
        .onChanged(of: verifying) { _, v in if v == nil { Task { await load() } } }
        .sheet(item: $sheet) { s in
            switch s {
            case .make: MakeTeamSheet(account: account, linkOut: linkOut) { Task { await load() } }
            case .invite: InviteSheet(account: account) { Task { await load() } }
            case .seats: if let t = state?.team { SeatsSheet(account: account, team: t, linkOut: linkOut) { Task { await load() } } }
            case .owner: if let t = state?.team { OwnerSheet(account: account, team: t) { Task { await load() } } }
            }
        }
        // Here, not on the member's row: the row goes once they're out of the team, and a retry goes on from there.
        .sheet(item: $removing) { r in RemoveSheet(account: account, removal: r) { Task { await load() } } }
        .sheet(isPresented: Binding(get: { sharing != nil }, set: { if !$0 { sharing = nil } })) {
            ShareVaultSheet(account: account, vault: sharing ?? "")
        }
        .alert("New team vault", isPresented: $naming) {
            TextField("Name", text: $vaultName)
            Button("Create") { makeVault() }
            Button("Cancel", role: .cancel) { vaultName = "" }
        }
        .confirmationDialog(t("Join {owner}'s team {team}?", ["owner": joining?.owner ?? "", "team": joining?.name ?? ""]), isPresented: Binding(get: { joining != nil }, set: { if !$0 { joining = nil } }), titleVisibility: .visible, presenting: joining) { i in
            Button("Join") {
                run(t("You’re in {owner}’s team {team} now.", ["owner": i.owner, "team": i.name])) {
                    try await model.call { [account] in try $0.joinTeam(account: account, team: i.team) }
                    // Joining synced: the plan is the team's now.
                    model.reload()
                }
            }
        } message: { _ in
            Text("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.")
        }
        .confirmationDialog(t("Leave {owner}'s team {team}?", ["owner": state?.team?.owner ?? "", "team": state?.team?.name ?? ""]), isPresented: $leavingTeam, titleVisibility: .visible) {
            Button("Leave team", role: .destructive) {
                let name = state?.team?.name ?? ""
                run(t("You’ve left {team}.", ["team": name])) { try await model.call { [account] in try $0.leaveTeam(account: account) } }
            }
        } message: {
            Text(t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.")
                + (state?.team?.bought == true ? " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.") : ""))
        }
        .confirmationDialog(t("Delete {team}?", ["team": state?.team?.name ?? ""]), isPresented: $deleting, titleVisibility: .visible) {
            Button("Delete team", role: .destructive) {
                let name = state?.team?.name ?? ""
                run(t("{team} is deleted.", ["team": name])) { try await model.call { [account] in try $0.deleteTeam(account: account) } }
            }
        } message: {
            Text("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change.")
        }
    }

    // MARK: Sections

    private func invite(_ i: TeamInviteInfo) -> some View {
        Section {
            withTeam(t("{owner}’s team {team} invites you.", ["owner": i.owner]), team: i.name)
            Button { joining = i } label: { Label("Join", systemImage: "person.2") }.disabled(busy)
            Button("Decline") {
                run(t("Declined {owner}’s team {team}.", ["owner": i.owner, "team": i.name])) { try await model.call { [account] in try $0.declineTeam(account: account, team: i.team) } }
            }
            .disabled(busy)
        }
    }

    @ViewBuilder private func member(_ team: TeamInfo) -> some View {
        let v = ["owner": team.owner, "date": team.until.map(day) ?? ""]
        Section {
            withTeam(team.until == nil ? t("You’re in {owner}’s team {team}, not paid for yet.", v) : team.paid ? t("You’re in {owner}’s team {team}, paid until {date}.", v)
                : t("You’re in {owner}’s team {team}, its payment ran out on {date}.", v), team: team.name)
            // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
            manageLink(team)
            Button(role: .destructive) { leavingTeam = true } label: { Label("Leave team", systemImage: "rectangle.portrait.and.arrow.right") }
                .disabled(busy)
        }
    }

    @ViewBuilder private func owner(_ team: TeamInfo) -> some View {
        let others = team.members.filter { !$0.isMe }
        let seats = t("{n} seats paid for", n: Int(team.seats)) + (team.asked != team.seats ? " " + t("({count} asked for)", ["count": team.asked]) : "")
        let v = ["seats": seats, "date": team.until.map(day) ?? ""]
        Section {
            withTeam(team.until == nil ? t("{team}: {seats}, not paid for yet.", v) : team.paid ? t("{team}: {seats}, paid until {date}.", v)
                : t("{team}: {seats}, its payment ran out on {date}.", v), team: team.name)
            if let url = outsideLink(team.checkout, linkOut: linkOut) {
                Link(destination: url) { Label(t("Pay for {n} seats at {host}", n: Int(team.asked), ["host": url.host() ?? ""]), systemImage: "creditcard") }
            }
            if team.until == nil { Text("Once it’s paid for, invite the people it pays for.").foregroundStyle(Palette.muted) }
            manageLink(team)
        }
        Section("Members") {
            ForEach(team.members, id: \.username) { m in
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(m.username).foregroundStyle(Palette.fg)
                        Text(about(m)).font(.subheadline).foregroundStyle(Palette.muted)
                    }
                    Spacer()
                    if m.verified {
                        Image(systemName: "checkmark.seal.fill").foregroundStyle(Palette.accent).accessibilityLabel("Verified")
                    } else {
                        Button("Verify") { verifying = m.username }
                            .buttonStyle(.borderless).foregroundStyle(Palette.warn).fixedSize()
                            .accessibilityLabel(t("Verify {name}", ["name": m.username]))
                    }
                    if !m.isMe {
                        Button("Remove", role: .destructive) { remove(m.username) }
                            .buttonStyle(.borderless).fixedSize().disabled(busy)
                            .accessibilityLabel(t("Remove {name}", ["name": m.username]))
                    }
                }
            }
            ForEach(team.invited, id: \.self) { u in
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(u).foregroundStyle(Palette.fg)
                        Text("Invited").font(.subheadline).foregroundStyle(Palette.muted)
                    }
                    Spacer()
                    Button("Cancel invite") {
                        run(t("{name} isn’t invited any more.", ["name": u])) { try await model.call { [account] in try $0.teamUninvite(account: account, username: u) } }
                    }
                    .buttonStyle(.borderless).fixedSize().disabled(busy)
                }
            }
        }
        Section {
            Button { sheet = .invite } label: { Label("Invite", systemImage: "person.badge.plus") }
            Button { naming = true } label: { Label("Team vault", systemImage: "folder.badge.plus") }
            if offersSeats(team, linkOut: linkOut) {
                Button { sheet = .seats } label: { Label("Seats", systemImage: "person.3") }
            }
            if !others.isEmpty {
                Button { sheet = .owner } label: { Label("Hand over", systemImage: "person.2") }
            }
            Button(role: .destructive) { deleting = true } label: { Label("Delete team", systemImage: "trash") }
        }
        .disabled(busy)
    }

    /// *Manage subscription* (Stripe's portal), for whoever bought the team's subscription, owner or not.
    @ViewBuilder private func manageLink(_ team: TeamInfo) -> some View {
        if let url = outsideLink(team.manage, linkOut: linkOut) {
            Link(destination: url) { Label(t("Manage subscription at {host}", ["host": url.host() ?? ""]), systemImage: "creditcard") }
        }
    }

    private func about(_ m: TeamMemberInfo) -> String {
        let seen = m.lastActive.map { t("last signed in {date}", ["date": day($0)]) } ?? t("never signed in")
        let about = (m.isMe ? [t("you, the owner")] : [t("joined {date}", ["date": day(m.joined)]), seen]) + (m.covered ? [] : [t("No seat")])
        let s = about.joined(separator: " · ")
        return s.prefix(1).uppercased() + s.dropFirst()
    }

    // MARK: Work

    private func load() async {
        do {
            let s = try await model.call { [account] in try $0.team(account: account) }
            failed = nil
            // The server has no teams (after an error showed the screen): nothing to show.
            guard let s else { return dismiss() }
            state = s
        } catch { failed = errorText(error) }
    }

    /// One server call at a time, with the spinner up meanwhile; then the team again.
    private func run(_ done: String, _ work: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                try await work()
                model.flash(done)
            } catch { model.show(error) }
            await load()
        }
    }

    /// The vaults you own that list them come first: the dialog offers to take them out of those too.
    private func remove(_ username: String) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                let ids = try await model.call { [account] in try $0.teamVaults(account: account, username: username) }
                removing = Removal(username: username, vaults: ids.map { id in (id, model.vault(account: account, id: id).flatMap { $0.name.isEmpty ? nil : $0.name } ?? t("Unnamed vault")) })
            } catch { model.show(error) }
        }
    }

    /// A vault for the team: made, then its Share sheet, to add members with a role.
    private func makeVault() {
        let name = vaultName.trimmingCharacters(in: .whitespaces)
        vaultName = ""
        guard !name.isEmpty, !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                let id = try await model.call { [account] in try $0.createVault(account: account, name: name) }
                model.reload()
                sharing = id
            } catch { model.show(error) }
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
    let done: () -> Void
    @State private var name = ""
    @State private var seats = 2

    var body: some View {
        let n = name.trimmingCharacters(in: .whitespaces)
        FormSheet(title: t("Make a team"), go: t("Make team"), ready: !n.isEmpty) {
            try await model.call { [account, seats] in try $0.createTeam(account: account, name: n, seats: UInt32(seats)) }
            done()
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

/// Invite someone to the team by username, or make an invite link that brings whoever signs up with it in.
private struct InviteSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let done: () -> Void
    @State private var username = ""
    @State private var link: String?
    @State private var making = false
    @State private var linkError: String?

    var body: some View {
        let u = username.trimmingCharacters(in: .whitespaces).lowercased()
        FormSheet(title: t("Invite to your team"), go: t("Invite"), ready: !u.isEmpty) {
            try await model.call { [account] in try $0.teamInvite(account: account, username: u) }
            model.flash(t("Invited {name}.", ["name": u]))
            done()
        } content: {
            Section {
                TextField("Username", text: $username).plainInput()
            } footer: {
                Text("They join from Team in their own Plaintext.")
            }
            Section {
                Button(action: makeLink) {
                    Busy(making, t("Making a link"), small: true) { Label("Make an invite link instead", systemImage: "link") }
                }
                .disabled(making)
                if let linkError { Note(text: linkError, icon: "exclamationmark.circle", color: Palette.danger) }
                if let link {
                    QRImage(text: link).frame(maxWidth: 200).frame(maxWidth: .infinity)
                    Text(link).font(.caption.monospaced()).textSelection(.enabled)
                    Button { model.copy(link, what: t("Invite")) } label: { Label("Copy invite", systemImage: "doc.on.doc") }
                    ShareLink(item: link) { Label("Share invite", systemImage: "square.and.arrow.up") }
                }
            } footer: {
                if link != nil {
                    Text("It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other.")
                }
            }
        }
    }

    private func makeLink() {
        guard !making else { return }
        making = true
        linkError = nil
        Task {
            defer { making = false }
            do { link = try await model.call { [account] in try $0.teamInviteLink(account: account) } } catch { linkError = errorText(error) }
        }
    }
}

/// How many people the team pays for. Once it pays from your card, Stripe charges or credits the difference at once.
private struct SeatsSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let team: TeamInfo
    let linkOut: Bool
    let done: () -> Void
    @State private var seats: Int

    init(account: String, team: TeamInfo, linkOut: Bool, done: @escaping () -> Void) {
        (self.account, self.team, self.linkOut, self.done) = (account, team, linkOut, done)
        _seats = State(initialValue: max(Int(max(team.asked, team.seats)), team.members.count, 1))
    }

    var body: some View {
        // Shown at all, on a team your card pays for, only where paying outside the app is allowed (`offersSeats`).
        FormSheet(title: t("Seats"), go: t("Save")) {
            try await model.call { [account, seats] in try $0.setTeamSeats(account: account, seats: UInt32(seats)) }
            done()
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

/// Hand the team to another member.
private struct OwnerSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let team: TeamInfo
    let done: () -> Void
    @State private var pick = ""

    var body: some View {
        let others = team.members.filter { !$0.isMe }.map(\.username)
        FormSheet(title: t("Hand over the team"), go: t("Hand over"), ready: others.contains(pick)) {
            try await model.call { [account, pick] in try $0.setTeamOwner(account: account, username: pick) }
            model.flash(t("{name} owns the team now.", ["name": pick]))
            done()
        } content: {
            Section {
                Picker("New owner", selection: $pick) {
                    ForEach(others, id: \.self) { Text($0).tag($0) }
                }
            } footer: {
                Text(t("They manage it from then on.") + (team.bought ? " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.") : ""))
            }
        }
        .onAppear { if pick.isEmpty { pick = others.first ?? "" } }
    }
}

/// Remove someone from the team, and from the vaults you own that list them (with a new key), if you like.
/// What's still to do survives a failed try: the team won't remove them twice, and each vault once.
private struct RemoveSheet: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let username: String
    let done: () -> Void
    @State private var vaults: [(id: String, name: String)]
    @State private var removed = false
    @State private var also = true

    init(account: String, removal: TeamView.Removal, done: @escaping () -> Void) {
        (self.account, self.username, self.done) = (account, removal.username, done)
        _vaults = State(initialValue: removal.vaults)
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
            done()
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
