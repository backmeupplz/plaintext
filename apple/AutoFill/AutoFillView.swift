import SwiftUI

/// The sheet: unlock, then the site's passkeys and logins (or one-time codes)
/// first, every one under search, and the generator one tap away (UI.md "Autofill").
struct AutoFillView: View {
    @ObservedObject var model: AutoFillModel
    @State private var generating = false
    /// A login from the search or "All logins" that isn't saved for this site.
    @State private var confirming: ItemSummary?

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Plaintext")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { model.cancel() }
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
                .alert(confirming.map { s in model.sites.first.map { "Fill \(s.title)? It isn't saved for \(host($0))." } ?? "Fill \(s.title)? This app doesn't say which website it signs in to." } ?? "",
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
            Message(icon: Biometrics.icon, text: "Unlock Plaintext to fill") {
                Button { Task { await model.unlock() } } label: {
                    if model.unlocking { ProgressView().tint(Palette.accentFg) } else { Text("Unlock with \(Biometrics.name ?? Biometrics.fallback)") }
                }
                .buttonStyle(PrimaryButtonStyle(busy: model.unlocking))
                .disabled(model.unlocking)
            }
        } else {
            switch model.request {
            case .list, .codes: list
            case .register(let rp, let user, _, _): register(rp: rp, user: user)
            case .login, .code, .passkey: ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var list: some View {
        List {
            if let p = model.passkeyRequest {
                Section("Passkeys for \(p.rp)") {
                    let keys = model.passkeys
                    if keys.isEmpty {
                        Text("No passkey for this site is saved in Plaintext.").foregroundStyle(Palette.muted)
                    }
                    // A conflict copy holds the same passkey again: tell them apart by item.
                    ForEach(keys.map { ("\($0.accountId)/\($0.vaultId)/\($0.itemId)/\($0.credentialId.base64EncodedString())", $0) }, id: \.0) { _, k in
                        Button { Task { await model.signIn(k, hash: p.clientDataHash) } } label: {
                            Row(title: k.title.isEmpty ? k.rpId : k.title, subtitle: k.userName, icon: "person.badge.key")
                        }
                        .accessibilityLabel("Sign in with the passkey for \(k.userName)")
                    }
                }
            }
            if model.query.isEmpty, !model.suggested.isEmpty {
                Section(model.sites.first.map { "Saved for \(host($0))" } ?? "Saved for this site") {
                    rows(model.suggested, saved: true)
                }
            }
            Section(model.query.isEmpty ? (model.wantsCode ? "All one-time codes" : "All logins") : "Results") {
                let all = model.all
                if all.isEmpty {
                    Text(model.query.isEmpty ? (model.wantsCode ? "No one-time codes yet." : "No logins yet.") : "Nothing matches “\(model.query)”.").foregroundStyle(Palette.muted)
                }
                // Without a site (an app that names none) there's nothing to check against: each one asks, so an app
                // posing as another gets nothing with one tap.
                rows(all, saved: false)
            }
        }
        .disabled(model.busy)
        // Signing in with a passkey.
        .overlay { if model.busy { ProgressView() } }
        .searchable(text: $model.query, prompt: model.wantsCode ? "Search one-time codes" : "Search logins")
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
                Row(title: s.title, subtitle: s.subtitle, icon: nil)
            }
            .accessibilityLabel("Fill \(s.title)\(s.subtitle.isEmpty ? "" : ", \(s.subtitle)")")
        }
    }

    private func register(rp: String, user: String) -> some View {
        VStack(spacing: 16) {
            Image(systemName: "person.badge.key").font(.system(size: 44)).foregroundStyle(Palette.accent)
            Text("Save a passkey for \(rp)?").font(.title3.bold()).multilineTextAlignment(.center)
            if !user.isEmpty { Text(user).foregroundStyle(Palette.muted) }
            Text("It goes into your login for this site, or a new one in your default vault, and syncs to your other devices.")
                .font(.callout).foregroundStyle(Palette.muted).multilineTextAlignment(.center)
            Button { Task { await model.register() } } label: {
                if model.busy { ProgressView().tint(Palette.accentFg) } else { Text("Save passkey") }
            }
            .buttonStyle(PrimaryButtonStyle(busy: model.busy))
            .disabled(model.busy)
        }
        .padding(24)
        .frame(maxWidth: 420, maxHeight: .infinity)
    }

    /// `https://accounts.example.com/login` → `accounts.example.com`.
    private func host(_ site: String) -> String {
        URL(string: site.contains("://") ? site : "https://\(site)")?.host ?? site
    }
}

private struct Row: View {
    let title: String
    let subtitle: String
    let icon: String?

    var body: some View {
        HStack(spacing: 12) {
            if let icon {
                Image(systemName: icon).font(.title3).frame(width: 36, height: 36).foregroundStyle(Palette.accent)
            } else {
                Monogram(title: title, size: 36)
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
