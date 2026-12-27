import SwiftUI

/// The sheet: unlock, then the site's passkeys and logins (or one-time codes)
/// first, every one under search, and the generator one tap away (UI.md "Autofill"); or the cards and identities
/// to insert a field of, or a login to save.
struct AutoFillView: View {
    @ObservedObject var model: AutoFillModel
    @State private var generating = false
    /// A login from the search or "All logins" that isn't saved for this site.
    @State private var confirming: ItemSummary?

    var body: some View {
        NavigationStack {
            content
                // By value: a card's number is read only once it's opened, not for every row as the list draws.
                .navigationDestination(for: String.self) { key in
                    if let s = model.profiles.first(where: { "\($0.accountId)/\($0.vaultId)/\($0.id)" == key }) { fields(s) }
                }
                .navigationTitle("Plaintext")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { model.cancel() }
                            // Not while a login or a passkey is being saved: it may already be on the server.
                            .disabled(model.finished || (model.busy && { switch model.request { case .save, .register: true; default: false } }()))
                    }
                    if model.unlocked, case .list = model.request {
                        ToolbarItem(placement: .primaryAction) {
                            Button {
                                generating = true
                            } label: {
                                Label("Generate a password", systemImage: "wand.and.stars")
                            }
                        }
                    }
                }
                .sheet(isPresented: $generating) {
                    GeneratorSheet(model: model)
                }
                .alert(confirming.map { s in model.sites.first.map { t("Fill {title}? It isn't saved for {host}.", ["title": s.title, "host": host($0)]) } ?? t("Fill {title}? This app doesn't say which website it signs in to.", ["title": s.title]) } ?? "",
                       isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }), presenting: confirming) { s in
                    Button("Fill") { model.fill(account: s.accountId, vault: s.vaultId, item: s.id) }
                    Button("Cancel", role: .cancel) {}
                }
        }
        .tint(Palette.accent)
        .task { await model.unlock() }
    }

    @ViewBuilder private var content: some View {
        if let p = model.problem {
            Message(icon: "lock", text: p) {
                if model.signedOut {
                    // Nothing to try here: the app asks for the password.
                } else if !model.unlocked {
                    Button("Try again") { Task { await model.unlock() } }
                        .buttonStyle(PrimaryButtonStyle())
                } else if model.hasScreen {
                    // A failed passkey sign-in or save: back to the list or the save screen.
                    Button("Back") { model.problem = nil }
                        .buttonStyle(PrimaryButtonStyle())
                }
            }
        } else if !model.unlocked {
            Message(icon: Biometrics.icon, text: { if case .save = model.request { t("Unlock Plaintext") } else { t("Unlock Plaintext to fill") } }()) {
                Button { Task { await model.unlock() } } label: {
                    if model.unlocking { ProgressView().tint(Palette.accentFg) } else { Text(t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])) }
                }
                .buttonStyle(PrimaryButtonStyle(busy: model.unlocking))
                .disabled(model.unlocking)
            }
        } else {
            switch model.request {
            case .list, .codes: list
            case .register(let rp, let user, _, _, _): RegisterView(model: model, rp: rp, user: user).searchable(text: $model.query, prompt: t("Search logins"))
            case .text: profiles
            case let .save(page, _, password, _):
                if let o = model.saveOffer { save(o, host: host(page), password: password) } else { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
            case .login, .code, .passkey: ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var list: some View {
        List {
            if let p = model.passkeyRequest {
                Section(t("Passkeys for {site}", ["site": p.rp])) {
                    let keys = model.passkeys
                    if keys.isEmpty {
                        Text("No passkey for this site is saved in Plaintext.").foregroundStyle(Palette.muted)
                    }
                    // A conflict copy holds the same passkey again: tell them apart by item.
                    ForEach(keys.map { ("\($0.accountId)/\($0.vaultId)/\($0.itemId)/\($0.credentialId.base64EncodedString())", $0) }, id: \.0) { _, k in
                        Button { Task { await model.signIn(k, hash: p.clientDataHash, prf: p.prf) } } label: {
                            Row(title: k.title.isEmpty ? k.rpId : k.title, subtitle: k.userName, icon: "person.badge.key")
                        }
                        .accessibilityLabel(t("Sign in with the passkey for {username}", ["username": k.userName]))
                    }
                }
            }
            if model.query.isEmpty, !model.suggested.isEmpty {
                Section(model.sites.first.map { t("Saved for {host}", ["host": host($0)]) } ?? t("Saved for this site")) {
                    rows(model.suggested, saved: true)
                }
            }
            Section(model.query.isEmpty ? (model.wantsCode ? t("All one-time codes") : t("All logins")) : t("Results")) {
                let all = model.all
                if all.isEmpty {
                    Text(model.query.isEmpty ? (model.wantsCode ? t("No one-time codes yet.") : t("No logins yet.")) : t("Nothing matches “{query}”.", ["query": model.query])).foregroundStyle(Palette.muted)
                }
                // Without a site (an app that names none) there's nothing to check against: each one asks, so an app
                // posing as another gets nothing with one tap.
                rows(all, saved: false)
            }
        }
        .disabled(model.busy)
        // Signing in with a passkey.
        .overlay { if model.busy { ProgressView() } }
        .searchable(text: $model.query, prompt: model.wantsCode ? t("Search one-time codes") : t("Search logins"))
    }

    /// Logins (or their one-time codes) to fill; ones not `saved` for this site ask first (a look-alike
    /// domain gets nothing with one tap).
    private func rows(_ items: [ItemSummary], saved: Bool) -> some View {
        // Keyed by account and vault too: two accounts can open the same vault.
        let key = { (s: ItemSummary) in "\(s.accountId)/\(s.vaultId)/\(s.id)" }
        let here = Set(model.suggested.map(key))
        return ForEach(items.map { (key($0), $0) }, id: \.0) { k, s in
            Button {
                if saved || here.contains(k) {
                    model.fill(account: s.accountId, vault: s.vaultId, item: s.id)
                } else {
                    confirming = s
                }
            } label: {
                Row(title: s.title, subtitle: s.subtitle, icon: nil, brand: s.brand)
            }
            .accessibilityLabel(t("Fill {title}", ["title": s.title + (s.subtitle.isEmpty ? "" : ", \(s.subtitle)")]))
        }
    }

    /// Cards, then identities; one opens its fields, and the one tapped goes into the field.
    private var profiles: some View {
        let all = model.profiles
        return List {
            ForEach([("card", t("Cards"), "creditcard", t("No cards are saved in Plaintext yet.")), ("identity", t("Identities"), "person.text.rectangle", t("No identities are saved in Plaintext yet."))], id: \.0) { kind, name, icon, empty in
                Section(name) {
                    let items = all.filter { $0.kind == kind }
                    if items.isEmpty { Text(empty).foregroundStyle(Palette.muted) }
                    ForEach(items.map { ("\($0.accountId)/\($0.vaultId)/\($0.id)", $0) }, id: \.0) { key, s in
                        NavigationLink(value: key) { Row(title: s.title, subtitle: s.subtitle, icon: icon) }
                    }
                }
            }
        }
    }

    private func fields(_ s: ItemSummary) -> some View {
        let fields = model.fields(of: s)
        return List {
            if fields.isEmpty { Text(t("{title} has nothing to fill here.", ["title": s.title])).foregroundStyle(Palette.muted) }
            ForEach(fields.indices, id: \.self) { i in
                Button { model.insert(fields[i].text) } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(fields[i].label).font(.subheadline).foregroundStyle(Palette.muted)
                        Text(fields[i].shown).foregroundStyle(Palette.fg)
                    }
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
            }
        }
        .navigationTitle(s.title)
    }

    /// The extension's save offer (popup.js `offerSave`): a shared vault is named, since everyone in it gets the
    /// password, and only enough of the password shows to tell it's the one just typed.
    private func save(_ o: SaveOffer, host: String, password: String) -> some View {
        let update = o.offer == "update"
        let question = !update ? t("Save the login you just used on {host}?", ["host": host])
            : o.username.isEmpty
            ? (o.vault.isEmpty ? t("Update the saved password for this login on {host}?", ["host": host]) : t("Update the saved password for this login on {host}, in the shared vault {vault}?", ["host": host, "vault": o.vault]))
            : (o.vault.isEmpty ? t("Update the saved password for {name} on {host}?", ["name": o.username, "host": host]) : t("Update the saved password for {name} on {host}, in the shared vault {vault}?", ["name": o.username, "host": host, "vault": o.vault]))
        let chars = Array(password)
        let hint = chars.count >= 8 ? t("{shown}, {n} characters", n: chars.count, ["shown": "\u{2068}\(chars[0])••••••\(chars[chars.count - 1])\u{2069}"]) : t("{n} characters", n: chars.count)
        return VStack(spacing: 16) {
            Image(systemName: "key").font(.system(size: 44)).foregroundStyle(Palette.accent)
            Text(question).font(.title3.bold()).multilineTextAlignment(.center)
            VStack(spacing: 4) {
                Text(o.username.isEmpty ? t("No username") : t("Username: {name}", ["name": o.username]))
                Text(update ? t("New password: {hint}", ["hint": hint]) : t("Password: {hint}", ["hint": hint]))
            }
            .font(.callout).foregroundStyle(Palette.muted).multilineTextAlignment(.center)
            Button { Task { await model.save() } } label: {
                if model.busy { ProgressView().tint(Palette.accentFg) } else { Text(update ? t("Update") : t("Save")) }
            }
            .buttonStyle(PrimaryButtonStyle(busy: model.busy))
            .disabled(model.busy || model.finished)
            Button(t("Not now")) { model.cancel() }
                .disabled(model.busy || model.finished)
        }
        .padding(24)
        .frame(maxWidth: 420, maxHeight: .infinity)
    }

    /// `https://accounts.example.com/login` → `accounts.example.com`.
    private func host(_ site: String) -> String {
        URL(string: site.contains("://") ? site : "https://\(site)")?.host ?? site
    }
}

/// A new passkey: where it goes is picked already, so saving is one tap; any other login is a tap or a search away.
private struct RegisterView: View {
    @ObservedObject var model: AutoFillModel
    let rp: String
    let user: String
    @Environment(\.isSearching) private var searching
    @Environment(\.dismissSearch) private var dismissSearch

    /// With the keyboard up, an iPhone has room only for what the search found; a pick or Cancel brings the rest back.
    private var typing: Bool {
        #if os(iOS)
        searching
        #else
        false
        #endif
    }

    var body: some View {
        let (list, place) = model.placesNow
        let several = Dictionary(model.core.accounts().map { ($0.id, accountLabel($0)) }, uniquingKeysWith: { a, _ in a })
        return List {
            if !typing {
                Section {
                    VStack(spacing: 8) {
                        Image(systemName: "person.badge.key").font(.system(size: 36)).foregroundStyle(Palette.accent)
                        Text(t("Save a passkey for {site}?", ["site": rp])).font(.title3.bold()).multilineTextAlignment(.center)
                        if !user.isEmpty { Text(user).foregroundStyle(Palette.muted) }
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            Section(t("Where to save it")) {
                ForEach(list, id: \.key) { p in
                    Button {
                        model.picked = p
                        if typing { dismissSearch() }
                    } label: {
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(p.item.isEmpty ? t("New login") : p.title.isEmpty ? t("Untitled") : p.title).foregroundStyle(Palette.fg)
                                Text([p.username, vaultName(p.vaultName), several.count > 1 ? several[p.account] ?? "" : ""].filter { !$0.isEmpty }.joined(separator: " · "))
                                    .font(.subheadline).foregroundStyle(Palette.muted)
                                if !p.others.isEmpty { Text(t("Shared with {names}", ["names": p.others.joined(separator: ", ")])).font(.footnote).foregroundStyle(Palette.warn) }
                            }
                            Spacer(minLength: 0)
                            Image(systemName: p.key == place?.key ? "checkmark.circle.fill" : "circle").font(.title3).foregroundStyle(p.key == place?.key ? Palette.accent : Palette.muted)
                        }
                        .contentShape(Rectangle())
                        .frame(minHeight: 44)
                    }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(p.key == place?.key ? .isSelected : [])
                }
            }
        }
        .disabled(model.busy)
        .safeAreaInset(edge: .bottom) {
            if !typing {
                VStack(spacing: 12) {
                    if let place, !place.others.isEmpty {
                        Text(t("Everyone in {vault} will be able to use this passkey too: {names}.", ["vault": vaultName(place.vaultName), "names": place.others.joined(separator: ", ")]))
                            .font(.callout).foregroundStyle(Palette.warn).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    Button { if let place { Task { await model.register(place) } } } label: {
                        if model.busy { ProgressView().tint(Palette.accentFg) } else { Text("Save passkey") }
                    }
                    .buttonStyle(PrimaryButtonStyle(busy: model.busy))
                    .disabled(model.busy || place == nil)
                }
                .frame(maxWidth: 420)
                .padding(16)
                .frame(maxWidth: .infinity)
                .background(.bar)
            }
        }
    }
}

private struct Row: View {
    let title: String
    let subtitle: String
    let icon: String?
    var brand = ""

    var body: some View {
        HStack(spacing: 12) {
            if let icon {
                Image(systemName: icon).font(.title3).frame(width: 36, height: 36).foregroundStyle(Palette.accent)
            } else {
                ItemTile(title: title, brand: brand, size: 36)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(title).foregroundStyle(Palette.fg).lineLimit(1)
                if !subtitle.isEmpty { Text(subtitle).font(.subheadline).foregroundStyle(Palette.muted).lineLimit(1) }
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
        .frame(minHeight: 44)
    }
}

private struct Message<Actions: View>: View {
    let icon: String
    let text: String
    @ViewBuilder var actions: Actions

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: icon).font(.system(size: 40)).foregroundStyle(Palette.muted)
            Text(text).multilineTextAlignment(.center).foregroundStyle(Palette.fg)
            actions
        }
        .padding(24)
        .frame(maxWidth: 420, maxHeight: .infinity)
    }
}

/// A new random password, filled into the page's password field.
private struct GeneratorSheet: View {
    @ObservedObject var model: AutoFillModel
    @Environment(\.dismiss) private var dismiss
    @State private var password = GeneratorSheet.make()

    static func make() -> String { generatePassword(recipe: .random(length: 20, digits: true, symbols: true)) }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                Text(password)
                    .font(.system(.title3, design: .monospaced))
                    .textSelection(.disabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .background(Palette.code, in: RoundedRectangle(cornerRadius: 10))
                    .accessibilityLabel("Generated password")
                StrengthMeter(password: password)
                Button("Fill this password") { model.fill(password: password) }
                    .buttonStyle(PrimaryButtonStyle())
                Text("Save the login in Plaintext afterwards: filling doesn't save it.")
                    .font(.footnote).foregroundStyle(Palette.muted)
                Spacer()
            }
            .padding(20)
            .navigationTitle("New password")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Back") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    Button { password = GeneratorSheet.make() } label: { Label("Another one", systemImage: "arrow.clockwise") }
                }
            }
        }
        .frame(minWidth: 360, minHeight: 320)
    }
}
