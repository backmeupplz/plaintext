import SwiftUI

func roleName(_ r: Role?) -> String {
    switch r {
    case .owner: return t("Can manage")
    case .writer: return t("Can edit")
    case .reader: return t("Can view")
    case nil: return t("Access ended")
    }
}

/// Initials in small circles: who a vault is shared with.
struct Avatars: View {
    let names: [String]
    var body: some View {
        HStack(spacing: -6) {
            ForEach(names.prefix(4), id: \.self) { n in
                Circle().fill(Palette.surface).overlay(Circle().stroke(Palette.bg, lineWidth: 2))
                    .overlay(Text(n.prefix(1).uppercased()).font(.caption2.weight(.semibold)).foregroundStyle(Palette.muted))
                    .frame(width: 22, height: 22)
            }
            if names.count > 4 { Text(verbatim: "+\(names.count - 4)").font(.caption2).foregroundStyle(Palette.muted).padding(.leading, 8) }
        }
        .accessibilityLabel(t("Shared with {names}", ["names": names.joined(separator: ", ")]))
    }
}

struct VaultsView: View {
    @EnvironmentObject var model: AppModel
    @State private var creating: String?
    @State private var leaving: AppModel.LeaveRequest?

    var body: some View {
        List {
            ForEach(model.accounts, id: \.id) { a in
                Section {
                    ForEach(model.vaults.filter { $0.accountId == a.id }, id: \.key) { v in
                        NavigationLink { VaultDetail(account: v.accountId, vault: v.id).leavesWithPage().id(v.key) } label: {
                            HStack(spacing: 12) {
                                Image(systemName: v.members.count > 1 ? "person.2.fill" : "lock.fill").foregroundStyle(Palette.accent).frame(width: 28)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(vaultName(v.name)).foregroundStyle(Palette.fg)
                                    Text(t("{n} items", n: Int(v.itemCount)) + " · " + roleName(v.role)).font(.subheadline).foregroundStyle(Palette.muted)
                                }
                                Spacer()
                                if v.members.count > 1 { Avatars(names: v.members) }
                            }
                            .frame(minHeight: 52)
                        }
                        .listRowBackground(Palette.surface)
                    }
                    // Vaults the last sync couldn't update or that count against this account's storage.
                    ForEach(Array(zip(a.problems, a.problemVaults).compactMap { p, v in v.map { (p, $0) } }.enumerated()), id: \.offset) { _, row in
                        let (p, id) = row
                        HStack(spacing: 12) {
                            Image(systemName: "exclamationmark.circle.fill").foregroundStyle(Palette.warn).frame(width: 28)
                            Text(model.problemText(p)).font(.subheadline).foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
                            Spacer()
                            Button("Leave…") { Task { leaving = await model.leaveRequest(account: a.id, vault: id) } }
                                .buttonStyle(.borderless)
                        }
                        .frame(minHeight: 52)
                        .listRowBackground(Palette.surface)
                    }
                    Button { creating = a.id } label: { Label("New vault", systemImage: "plus") }
                        .listRowBackground(Palette.surface)
                    // Its own for each account: in the iPad's and Mac's columns one takes another's place.
                    // Its own colour: the Mac turns a picked row's text white, over this list's light background.
                    NavigationLink { PeopleView(account: a.id).leavesWithPage().id(a.id) } label: { Label { Text("People").foregroundStyle(Palette.fg) } icon: { Image(systemName: "person.2").foregroundStyle(Palette.accent) } }
                        .listRowBackground(Palette.surface)
                } header: {
                    Text(model.accounts.count > 1 ? accountLabel(a) : t("Vaults"))
                }
            }
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Vaults")
        .leaveDialog($leaving)
        .modifier(NewVaultDialog(account: $creating))
    }
}

/// *New vault* in `account`, while it's set: asks its name, makes it and runs `made` with its id.
struct NewVaultDialog: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var account: String?
    var made: (_ account: String, _ id: String) -> Void = { _, _ in }
    @State private var name = ""
    @State private var busy = false

    func body(content: Content) -> some View {
        content
            // Making it.
            .overlay { if busy { Pending() } }
            .alert("New vault", isPresented: Binding(get: { account != nil }, set: { if !$0 { account = nil } })) {
                TextField("Name", text: $name)
                Button("Create") { create() }
                Button("Cancel", role: .cancel) { name = "" }
            }
    }

    private func create() {
        guard let a = account, !name.isEmpty, !busy else { return }
        let n = name
        name = ""
        busy = true
        Task {
            defer { busy = false }
            do {
                let id = try await model.call { try $0.createVault(account: a, name: n) }
                model.reload()
                made(a, id)
            } catch { model.show(error) }
        }
    }
}

/// Over a vault's list: who's in it, and *Share* (or *Members*, when you can only see them), which opens its people.
struct VaultBar: ViewModifier {
    @EnvironmentObject var model: AppModel
    @State private var open: Nav?

    func body(content: Content) -> some View {
        content
            // An empty list's note is only as tall as its text: the bar goes on top of the pane, not of that.
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .top, spacing: 0) {
                if !model.selecting, let (a, id) = model.vaultInView, let v = model.vault(account: a, id: id) {
                    HStack(spacing: 10) {
                        // As much as a narrow list has room for.
                        let count = t("{n} members", n: v.members.count)
                        ViewThatFits(in: .horizontal) {
                            if v.members.count > 1 { HStack(spacing: 10) { Avatars(names: v.members); Text(roleName(v.role) + " · " + count) } }
                            Text(roleName(v.role) + " · " + count)
                            Text(count)
                        }
                        .font(.subheadline).foregroundStyle(Palette.muted).lineLimit(1)
                        Spacer(minLength: 0)
                        Button { open = .vault(account: a, id: id) } label: {
                            v.shareable ? Label("Share", systemImage: "person.badge.plus") : Label("Members", systemImage: "person.2")
                        }
                        .buttonStyle(.bordered)
                        .fixedSize()
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(Palette.bg)
                }
            }
            .sheet(isPresented: Binding(get: { open != nil }, set: { if !$0 { open = nil } })) {
                if case .vault(let a, let id)? = open { VaultSheet(account: a, vault: id) }
            }
    }
}

extension VaultInfo {
    /// Whether you can add people to it and change their access. Never the Account vault: it holds the account's login.
    var shareable: Bool { role == .owner && !isAccount }
}

/// A vault's people over what's on screen.
struct VaultSheet: View {
    @Environment(\.dismiss) private var dismiss
    let account: String
    let vault: String

    var body: some View {
        NavigationStack {
            VaultDetail(account: account, vault: vault)
                .inlineTitle()
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .holdsLinks()
        #if os(macOS)
        .frame(width: 480, height: 600)
        #endif
    }
}

/// A vault's people (UI.md "Share vault"): whoever manages it adds someone at the top, and changes each member's access
/// or removes them below. Its activity, name and leaving it come last.
struct VaultDetail: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let vault: String
    @State private var members: [MemberInfo] = []
    @State private var loaded = false
    @State private var removing: MemberInfo?
    @State private var working: String?
    @State private var renaming = false
    @State private var newName = ""
    @State private var leaving: AppModel.LeaveRequest?
    @Environment(\.dismiss) private var dismiss

    private var info: VaultInfo? { model.vault(account: account, id: vault) }
    private var owner: Bool { info?.role == .owner }

    private var manages: Bool { info?.shareable == true }

    var body: some View {
        List {
            if manages { AddSomeone(account: account, vault: vault, members: members, working: $working) { await load() } }
            Section {
                ForEach(members, id: \.username) { m in
                    HStack(spacing: 12) {
                        Circle().fill(Palette.code).frame(width: 36, height: 36)
                            .overlay(Text(m.username.prefix(1).uppercased()).font(.headline).foregroundStyle(Palette.muted))
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 4) {
                                Text(m.isMe ? m.username + " " + t("(you)") : m.username).foregroundStyle(Palette.fg)
                                if m.verified && !m.isMe {
                                    Image(systemName: "checkmark.seal.fill").foregroundStyle(Palette.accent).font(.caption).accessibilityLabel("Verified")
                                }
                            }
                            Text([manages && !m.isMe ? nil : roleName(m.role), m.expires.map { t("until {date}", ["date": date(seconds: $0)]) }].compactMap { $0 }.joined(separator: " · "))
                                .font(.subheadline).foregroundStyle(Palette.muted)
                        }
                        Spacer(minLength: 0)
                        if !m.isMe && !m.verified {
                            NavigationLink { VerifyView(account: account, username: m.username) } label: { Text("Verify").foregroundStyle(Palette.warn) }
                                .fixedSize()
                        }
                        if manages && !m.isMe {
                            RoleMenu(label: t("Access for {name}", ["name": m.username]), role: m.role) { change(m, $0) } remove: { removing = m }
                                .disabled(working != nil)
                        }
                    }
                    .frame(minHeight: 52)
                    .listRowBackground(Palette.surface)
                    .swipeActions {
                        if owner && !m.isMe { Button("Remove", role: .destructive) { removing = m } }
                    }
                    .contextMenu {
                        if !m.isMe { NavigationLink("Verify…") { VerifyView(account: account, username: m.username) } }
                        if owner && !m.isMe { Button("Remove from vault", role: .destructive) { removing = m } }
                    }
                }
                if owner && !manages {
                    Text("This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key.")
                        .foregroundStyle(Palette.muted).listRowBackground(Palette.surface)
                }
            } header: {
                Text("Members")
            } footer: {
                if manages && members.count > 1 { Text("Lowering someone’s access replaces the vault key, as removing them does.") }
            }
            if owner {
                Section {
                    NavigationLink("Activity") { AuditView(account: account, vault: vault) }
                    Button("Rename vault") { newName = info?.name ?? ""; renaming = true }.disabled(working != nil)
                }
                .listRowBackground(Palette.surface)
            }
            // Not the default vault: new items go there.
            if let info, !info.isDefault {
                Section {
                    Button(info.members.count == 1 ? t("Delete vault") : t("Leave vault"), role: .destructive) { Task { leaving = await model.leaveRequest(account: account, vault: vault) } }
                }
                .listRowBackground(Palette.surface)
            }
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle(info.map { vaultName($0.name) } ?? t("Vault"))
        .overlay { if !loaded { Loading() } }
        .task {
            await load()
            loaded = true
        }
        .leaveDialog($leaving)
        // Left (here or elsewhere): there's nothing to show. A split view's
        // detail column may not close, so it says so instead.
        .onChanged(of: info == nil) { _, gone in if gone { dismiss() } }
        .overlay {
            if info == nil {
                Unavailable(title: t("You're no longer in this vault"), icon: "person.2.slash")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Palette.bg)
            }
        }
        .interactiveDismissDisabled(working != nil)
        .holdsLinks(while: working != nil)
        .confirmationDialog(t("Remove {name}?", ["name": removing?.username ?? ""]), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            Button("Remove", role: .destructive) { if let m = removing { remove(m) } }
        } message: {
            Text("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices.")
        }
        .alert("Rename vault", isPresented: $renaming) {
            TextField("Name", text: $newName)
            Button("Save") { rename(newName) }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func change(_ m: MemberInfo, _ role: Role) {
        guard working == nil, role != m.role else { return }
        let rank: (Role) -> Int = { $0 == .reader ? 0 : $0 == .writer ? 1 : 2 }
        working = rank(role) < rank(m.role) ? t("Replacing the vault key…") : t("Sharing")
        Task {
            defer { working = nil }
            do {
                // When it ends stays as it was, but an owner's access never does.
                try await model.call { try $0.shareVault(account: account, vault: vault, username: m.username, role: role, expires: role == .owner ? nil : m.expires) }
                model.reload()
                await load()
                model.flash(nowCan(m.username, role, info?.name ?? ""))
            } catch { model.show(error) }
        }
    }

    private func load() async {
        do { members = try await model.call { try $0.members(account: account, vault: vault) } } catch { model.show(error) }
    }

    private func rename(_ n: String) {
        guard working == nil else { return }
        working = t("Renaming the vault…")
        Task {
            defer { working = nil }
            do { try await model.call { try $0.renameVault(account: account, vault: vault, name: n) }; model.reload() } catch { model.show(error) }
        }
    }

    private func remove(_ m: MemberInfo) {
        guard working == nil else { return }
        working = t("Replacing the vault key…")
        Task {
            defer { working = nil }
            do {
                try await model.call { try $0.revoke(account: account, vault: vault, username: m.username) }
                model.reload()
                await load()
                model.flash(t("Removed {name}", ["name": m.username]))
            } catch { model.show(error) }
        }
    }
}

/// What someone may do in a vault, changed where it stands, and taking them out.
struct RoleMenu: View {
    let label: String
    let role: Role
    let change: (Role) -> Void
    let remove: () -> Void

    var body: some View {
        Menu {
            Picker(label, selection: Binding(get: { role }, set: change)) {
                ForEach([Role.reader, .writer, .owner], id: \.self) { Text(roleName($0)).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            Button("Remove from vault", role: .destructive, action: remove)
        } label: {
            HStack(spacing: 4) { Text(roleName(role)); Image(systemName: "chevron.up.chevron.down").font(.caption2.weight(.semibold)) }
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .accessibilityLabel(label)
        .accessibilityValue(roleName(role))
    }
}

/// What someone may do in a vault from now on, in a toast.
func nowCan(_ name: String, _ role: Role, _ vault: String) -> String {
    let said = ["name": name, "vault": vaultName(vault)]
    switch role {
    case .reader: return t("{name} can view {vault} now.", said)
    case .writer: return t("{name} can edit {vault} now.", said)
    case .owner: return t("{name} can manage {vault} now.", said)
    }
}

/// The top of a vault's people: names to pick (your team, the people of your other vaults) or an exact username, then
/// what they get.
private struct AddSomeone: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let vault: String
    let members: [MemberInfo]
    @Binding var working: String?
    let done: () async -> Void
    @State private var username = ""
    @State private var role = Role.writer
    @State private var expiry = 0
    @State private var found: String?
    @State private var foundVerified = false
    @State private var people: [UserData] = []
    @State private var finding = false
    @State private var error: String?

    private var typed: String { username.lowercased().trimmingCharacters(in: .whitespaces) }
    private var busy: Bool { finding || working != nil }

    var body: some View {
        Section {
            HStack {
                TextField("Their username", text: $username).plainInput().onSubmit(lookUp).disabled(working != nil)
                Button("Find", action: lookUp).buttonStyle(.borderless).disabled(typed.isEmpty || busy)
            }
            .listRowBackground(Palette.surface)
            if let found {
                VStack(alignment: .leading, spacing: 4) {
                    Label(foundVerified ? t("Verified") : t("Not verified yet"), systemImage: "checkmark.seal")
                        .foregroundStyle(foundVerified ? Palette.accent : Palette.warn)
                        .font(.subheadline)
                    Text(found).font(.caption.monospaced()).foregroundStyle(Palette.muted)
                }
                .listRowBackground(Palette.surface)
                Picker("Role", selection: $role) {
                    ForEach([Role.reader, .writer, .owner], id: \.self) { Text(roleName($0)).tag($0) }
                }
                .pickerStyle(.menu)
                .listRowBackground(Palette.surface)
                // Owners can't expire.
                if role != .owner {
                    Picker("Expires", selection: $expiry) {
                        Text("Never").tag(0)
                        Text("In a day").tag(86_400)
                        Text("In a week").tag(604_800)
                        Text("In 30 days").tag(2_592_000)
                    }
                    .pickerStyle(.menu)
                    .listRowBackground(Palette.surface)
                }
                Button(action: share) { Label("Share", systemImage: "person.badge.plus").frame(maxWidth: .infinity) }
                    .buttonStyle(.borderedProminent)
                    .labelStyle(.titleAndIcon) // As on "Add people" (People.swift).
                    .disabled(busy)
                    .listRowBackground(Palette.surface)
            } else {
                ForEach(people.filter { typed.isEmpty || $0.username.contains(typed) }.prefix(5), id: \.username) { p in
                    Button { username = p.username; lookUp() } label: {
                        HStack {
                            Label(p.username, systemImage: "person.crop.circle").foregroundStyle(Palette.fg)
                            Spacer()
                            if p.verified { Image(systemName: "checkmark.seal.fill").foregroundStyle(Palette.accent).font(.caption).accessibilityLabel("Verified") }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(busy)
                    .listRowBackground(Palette.surface)
                }
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger).listRowBackground(Palette.surface) }
        } header: {
            Text("Add someone")
        } footer: {
            if let working {
                Working(text: working)
            } else {
                Text(t("People are found by their exact username on {server}.", ["server": accountLabel(model.account(account)).components(separatedBy: "@").last ?? t("this server")]))
            }
        }
        // A changed name isn't the person found: their fingerprint goes until they're looked up.
        .onChanged(of: username) { found = nil; error = nil }
        .task(id: members.map(\.username)) {
            // Without them (offline, a server that lists nobody), an exact username still works.
            people = (try? await model.call { try $0.peopleToAdd(account: account, vault: vault) }) ?? []
        }
    }

    private func lookUp() {
        let u = typed
        // Return in the field doesn't go through the disabled button.
        guard !u.isEmpty, !busy else { return }
        finding = true
        error = nil
        Task {
            defer { finding = false }
            do {
                let f = try await model.call { try $0.fingerprint(account: account, username: u) }
                let v = (try? await model.call { $0.isVerified(account: account, username: u) }) ?? false
                // The field changed meanwhile: this answer is about someone else.
                guard typed == u else { return }
                (found, foundVerified) = (f, v)
            } catch {
                guard typed == u else { return }
                found = nil
                self.error = errorText(error)
            }
        }
    }

    private func share() {
        // Only whom Find found: a typo can be someone else.
        guard found != nil, working == nil else { return }
        let (u, r) = (typed, role)
        let exp: UInt64? = expiry == 0 || r == .owner ? nil : UInt64(Date().timeIntervalSince1970) + UInt64(expiry)
        working = t("Sharing")
        error = nil
        Task {
            defer { working = nil }
            do {
                try await model.call { try $0.shareVault(account: account, vault: vault, username: u, role: r, expires: exp) }
                model.reload()
                username = ""
                await done()
                model.flash(nowCan(u, r, model.vault(account: account, id: vault)?.name ?? ""))
            } catch { self.error = errorText(error) }
        }
    }
}

/// Both fingerprints and a QR to scan: proof the server didn't swap a key.
struct VerifyView: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let username: String
    @State private var theirs = ""
    @State private var mine = ""
    @State private var myCode = ""
    @State private var verified = false
    @State private var scanning = false
    @State private var marking = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code.")
                    .foregroundStyle(Palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                VStack(alignment: .leading, spacing: 6) {
                    Text(t("{name}’s fingerprint", ["name": username])).font(.subheadline.weight(.medium)).foregroundStyle(Palette.muted)
                    CodeBlock(text: theirs, size: .title3)
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text("Your fingerprint").font(.subheadline.weight(.medium)).foregroundStyle(Palette.muted)
                    CodeBlock(text: mine, size: .title3)
                }
                if !myCode.isEmpty {
                    QRImage(text: myCode).frame(maxWidth: 220).frame(maxWidth: .infinity)
                    Text(t("Let {name} scan this.", ["name": username])).font(.footnote).foregroundStyle(Palette.muted).frame(maxWidth: .infinity)
                }
                if verified {
                    Label(t("{name} is verified", ["name": username]), systemImage: "checkmark.seal.fill").foregroundStyle(Palette.accent).font(.headline)
                } else {
                    Button { scanning = true } label: { Label("Scan their code", systemImage: "qrcode.viewfinder") }.buttonStyle(PrimaryButtonStyle())
                    Button { mark() } label: {
                        Busy(marking, t("Verifying")) { Text("The numbers match") }
                    }
                    .buttonStyle(SecondaryButtonStyle())
                    .disabled(theirs.isEmpty || marking)
                }
            }
            .padding(24)
            .frame(maxWidth: 560)
            .frame(maxWidth: .infinity)
        }
        .background(Palette.bg)
        .navigationTitle(t("Verify {name}", ["name": username]))
        .inlineTitle()
        .task {
            // Without theirs there's nothing to compare: say why.
            do { theirs = try await model.call { try $0.fingerprint(account: account, username: username) } } catch { model.show(error) }
            mine = model.account(account)?.fingerprint ?? ""
            myCode = (try? model.core.myVerifyCode(account: account)) ?? ""
            verified = (try? await model.call { $0.isVerified(account: account, username: username) }) ?? false
        }
        .sheet(isPresented: $scanning) {
            CodeScanner(title: t("Scan their code"), prompt: t("Ask {name} to open Verify on their device.", ["name": username])) { code in
                do {
                    let who = try await model.call { try $0.verifyScanned(account: account, code: code) }
                    if who == username { verified = true }
                    model.flash(t("{name} is verified", ["name": who]))
                    return nil
                } catch { return errorText(error) }
            }
        }
    }

    private func mark() {
        guard !marking else { return }
        marking = true
        Task {
            defer { marking = false }
            do {
                try await model.call { try $0.markVerified(account: account, username: username) }
                verified = true
            } catch { model.show(error) }
        }
    }
}

struct AuditView: View {
    @EnvironmentObject var model: AppModel
    let account: String
    let vault: String
    @State private var entries: [AuditData] = []
    @State private var loaded = false

    var body: some View {
        List(Array(entries.enumerated()), id: \.offset) { _, e in
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: e.text).foregroundStyle(Palette.fg)
                Text(date(seconds: e.ts)).font(.caption).foregroundStyle(Palette.muted)
            }
            .listRowBackground(Palette.surface)
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Activity")
        .overlay { if !loaded { Loading() } }
        .task {
            do { entries = try await model.call { try $0.audit(account: account, vault: vault) } } catch { model.show(error) }
            loaded = true
        }
    }
}

/// Who *Find* found, and whether they're verified.
struct FoundPerson {
    let name: String
    let verified: Bool
}

/// Someone by their exact username. What comes next goes only to `found`, whose key Find pinned, as a typo can be
/// someone else.
struct FindPerson: View {
    @EnvironmentObject var model: AppModel
    let account: String
    @Binding var username: String
    @Binding var found: FoundPerson?
    @Binding var busy: Bool
    @Binding var error: String?

    private var typed: String { username.lowercased().trimmingCharacters(in: .whitespaces) }

    var body: some View {
        HStack {
            TextField("Their username", text: $username).plainInput().onSubmit(lookUp)
            Button("Find", action: lookUp).buttonStyle(.borderless).disabled(typed.isEmpty || busy)
        }
        // A changed name isn't the person found.
        .onChanged(of: username) { found = nil }
        if let found {
            HStack(spacing: 6) {
                Text(found.name).fontWeight(.semibold).foregroundStyle(Palette.fg)
                Label(found.verified ? t("Verified") : t("Not verified yet"), systemImage: "checkmark.seal")
                    .foregroundStyle(found.verified ? Palette.accent : Palette.warn)
                    .font(.subheadline)
            }
        }
    }

    private func lookUp() {
        let u = typed
        // Return in the field doesn't go through the disabled button.
        guard !u.isEmpty, !busy else { return }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                _ = try await model.call { [account] in try $0.fingerprint(account: account, username: u) } // pins their key on first sight
                let v = (try? await model.call { [account] in $0.isVerified(account: account, username: u) }) ?? false
                // The field changed meanwhile: this answer is about someone else.
                guard typed == u else { return }
                found = FoundPerson(name: u, verified: v)
            } catch {
                guard typed == u else { return }
                found = nil
                self.error = errorText(error)
            }
        }
    }
}

/// Send one item to a person, sealed to their key, or make a link.
struct ShareItemSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @AppStorage(Prefs.linkPage) private var linkPage = defaultLinkPage()
    let ref: ItemRef
    let title: String
    @State private var mode = 0
    @State private var username = ""
    @State private var found: FoundPerson?
    @State private var personExpiry = 0
    @State private var linkExpiry = 86_400
    @State private var oneView = false
    /// What the link can show, and what the person left out of it.
    @State private var parts: [SharePart]?
    @State private var leftOut: Set<String> = []
    @State private var link: String?
    #if os(macOS)
    @State private var listing = false
    #endif
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Picker("", selection: $mode) {
                    Text("Send to a person").tag(0)
                    Text("Create a link").tag(1)
                }
                .pickerStyle(.segmented)
                .listRowBackground(Color.clear)
                if mode == 0 {
                    Section {
                        FindPerson(account: ref.account, username: $username, found: $found, busy: $busy, error: $error)
                        Picker("Expires", selection: $personExpiry) {
                            Text("Never").tag(0)
                            Text("In a day").tag(86_400)
                            Text("In a week").tag(604_800)
                        }
                    } footer: {
                        Text("It lands in their Inbox, encrypted to their key. Attachments stay in your vault.")
                    }
                } else if let link {
                    Section {
                        Text(link).font(.footnote.monospaced()).lineLimit(4)
                        ShareLink(item: link) { Label("Share link", systemImage: "square.and.arrow.up") }
                        Button { model.copy(link, what: t("Link")) } label: { Label("Copy link", systemImage: "doc.on.doc") }
                    } footer: {
                        Text("Anyone with this link can see this item until it expires.")
                    }
                } else {
                    Section {
                        Picker("Expires", selection: $linkExpiry) {
                            Text("In an hour").tag(3_600)
                            Text("In a day").tag(86_400)
                            Text("In a week").tag(604_800)
                            Text("In 30 days").tag(2_592_000)
                        }
                        Toggle("Only one view", isOn: $oneView)
                    } footer: {
                        Text("Anyone with this link can see this item until it expires. The key is in the link itself, so the server can't read it.")
                    }
                    if let parts, !parts.isEmpty {
                        Section("What the link shows") {
                            ForEach(parts, id: \.id) { p in
                                Toggle(p.label.isEmpty ? t("Field") : t(p.label), isOn: Binding(get: { !leftOut.contains(p.id) }, set: { on in if on { leftOut.remove(p.id) } else { leftOut.insert(p.id) } }))
                            }
                        }
                    }
                    #if os(macOS)
                    // Its own sheet: a view pushed in a sheet gets no Back there.
                    Section { Button("Your share links") { listing = true }.disabled(busy) }
                    #else
                    Section { NavigationLink("Your share links") { LinksView(account: ref.account) }.disabled(busy) }
                    #endif
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle(t("Share {title}", ["title": title]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(link == nil ? t("Cancel") : t("Done")) { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    if busy {
                        Waiting()
                    } else if mode == 0 {
                        Button("Send", action: send).disabled(found == nil)
                    } else if link == nil {
                        Button("Create", action: create).disabled(parts.map { !$0.isEmpty && leftOut.count == $0.count } ?? true)
                    }
                }
            }
            .task { parts = try? await model.call { $0.shareParts(account: ref.account, vault: ref.vault, id: ref.item) } }
        }
        // On the stack, not the form, which goes when it pushes *Your share links*.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 460, height: 380)
        .sheet(isPresented: $listing) {
            NavigationStack {
                LinksView(account: ref.account) { listing = false }
            }
            .frame(width: 460, height: 380)
        }
        #endif
    }

    private func send() {
        // Sealed to the key Find pinned.
        guard let u = found?.name else { return }
        let exp: UInt64? = personExpiry == 0 ? nil : UInt64(Date().timeIntervalSince1970) + UInt64(personExpiry)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { try $0.sendItem(account: ref.account, vault: ref.vault, id: ref.item, to: u, expires: exp) }
                model.flash(t("Sent to {name}", ["name": u]))
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }

    private func create() {
        let (page, exp, one) = (linkPage, UInt64(linkExpiry), oneView)
        let ids = (parts ?? []).map(\.id).filter { !leftOut.contains($0) }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do { link = try await model.call { try $0.createLink(account: ref.account, vault: ref.vault, id: ref.item, parts: ids, page: page, expiresIn: exp, oneView: one) } } catch { self.error = errorText(error) }
        }
    }
}

/// The account's own share links that still open (UI.md "Share links"): what each shows, and Delete link. Errors show
/// here, as it's in Settings and in an item's Share sheet, over the app's banner.
struct LinksView: View {
    @EnvironmentObject var model: AppModel
    let account: String
    /// In a sheet of its own (the Mac's, from Share): what its Done does.
    var done: (() -> Void)?
    @State private var links: [SharedLink]?
    @State private var error: String?
    @State private var deleting: SharedLink?
    /// The one being deleted: it leaves the list only once the server says it's gone.
    @State private var busy: String?
    /// The list went away while a link was being deleted: a refusal goes to the banner instead.
    private final class Shown { var now = true }
    @State private var shown = Shown()

    var body: some View {
        Form {
            if let error {
                Section {
                    Note(text: error, icon: "exclamationmark.circle", color: Palette.danger)
                    if links == nil { Button("Try again") { Task { await load() } } }
                }
            }
            if let links {
                if links.isEmpty {
                    Section { Text("No share links are open right now. To make one, open an item and choose Share.").foregroundStyle(Palette.muted) }
                } else {
                    Section { Text("Anyone who has one of these links can open it. Delete a link, and it stops opening.").foregroundStyle(Palette.muted) }
                }
                ForEach(links, id: \.id) { l in
                    Section {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: l.title.map { $0.isEmpty ? t("Untitled") : $0 } ?? t("Link without a title")).fontWeight(.semibold).foregroundStyle(Palette.fg)
                            Text(verbatim: shows(l)).font(.caption).foregroundStyle(Palette.muted)
                            Text(verbatim: ([t("Expires {date}", ["date": date(seconds: l.expires)])] + (l.viewsLeft.map { [t("{n} views left", n: Int($0))] } ?? [])).joined(separator: " · "))
                                .font(.caption).foregroundStyle(Palette.muted)
                        }
                        .accessibilityElement(children: .combine)
                        if let url = l.url {
                            Button { model.copy(url, what: t("Link")) } label: { Label("Copy link", systemImage: "doc.on.doc") }
                        }
                        Button(role: .destructive) { deleting = l } label: {
                            Busy(busy == l.id, t("Deleting"), small: true) { Label("Delete link", systemImage: "trash") }
                        }
                        .disabled(busy != nil)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .overlay { if links == nil && error == nil { Pending() } }
        .navigationTitle("Share links")
        .inlineTitle()
        .task { await load() }
        // Open until the server answers: a refusal has to be seen. An item link doesn't wait for it, since this is a page
        // of Settings too: gone, the refusal shows on the banner.
        .interactiveDismissDisabled(busy != nil)
        .navigationBarBackButtonHidden(busy != nil)
        .toolbar {
            if let done { ToolbarItem(placement: .confirmationAction) { Button("Done", action: done).disabled(busy != nil) } }
        }
        .onAppear { shown.now = true }
        .onDisappear { shown.now = false }
        .confirmationDialog(t("Delete this link?"), isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible, presenting: deleting) { l in
            Button("Delete link", role: .destructive) { delete(l) }
        } message: { _ in
            Text("It stops opening for everyone who has it, for good.")
        }
    }

    private func shows(_ l: SharedLink) -> String {
        if l.title == nil { return t("Made by an older version of Plaintext, so what it shows is unknown.") }
        if l.shows.isEmpty { return t("Shows only the title") }
        return t("Shows {what}", ["what": l.shows.map { $0.isEmpty ? t("Field") : t($0) }.joined(separator: ", ")])
    }

    private func load() async {
        error = nil
        do { links = try await model.call { [account] in try $0.links(account: account) } } catch is CancellationError {} catch { self.error = errorText(error) }
    }

    private func delete(_ l: SharedLink) {
        guard busy == nil else { return }
        busy = l.id
        error = nil
        let shown = shown
        Task {
            defer { busy = nil }
            do {
                try await model.call { [account] in try $0.deleteLink(account: account, id: l.id) }
                links?.removeAll { $0.id == l.id }
            } catch { if shown.now { self.error = errorText(error) } else { model.show(error) } }
        }
    }
}
