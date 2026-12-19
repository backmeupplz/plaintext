import SwiftUI

struct WatchtowerView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.split) private var split
    @AppStorage(Prefs.breachCheck) private var breachCheck = false
    @State private var checking = false
    /// Why the last breach check didn't finish.
    @State private var breachError: String?
    @State private var busy = false

    private func items(_ f: Finding) -> [WatchItem] { model.watch.filter { $0.findings.contains(f) } }
    private var breachedItems: [ItemSummary] { model.core.items(account: nil, vault: nil, query: "", archived: false).filter { model.breached[$0.key] != nil } }

    var body: some View {
        List {
            Section {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 10)], spacing: 10) {
                    stat(t("Weak"), items(.weak).count)
                    stat(t("Reused"), items(.reused).count)
                    stat(t("Breached"), breachCheck && breachError == nil && !checking ? breachedItems.count : nil)
                    stat(t("Unsecured"), items(.unsecured).count)
                    stat(t("No 2FA"), items(.noTwoFactor).count)
                }
                .padding(.vertical, 6)
            }
            .listRowBackground(Color.clear)
            Section {
                Toggle("Check for breached passwords", isOn: $breachCheck)
                    .onChange(of: breachCheck) { _, on in if on { check() } else { model.breached = [:] } }
                if checking {
                    HStack { ProgressView().controlSize(.small); Text("Checking…").foregroundStyle(Palette.muted) }
                } else if breachCheck, let breachError {
                    Note(text: breachError, icon: "exclamationmark.circle", color: Palette.danger)
                    Button("Try again", action: check)
                }
                #if os(macOS)
                // A Mac List draws a section footer like a header: one bold line, cut with "…". A row wraps.
                breachNote.font(.footnote).foregroundStyle(Palette.muted)
                #endif
            } footer: {
                #if !os(macOS)
                breachNote
                #endif
            }
            .listRowBackground(Palette.surface)
            group(t("Breached"), breachedItems.map { s in WatchItem(accountId: s.accountId, vaultId: s.vaultId, id: s.id, title: s.title, subtitle: t("Seen in {n} breaches", n: Int(model.breached[s.key] ?? 0)), findings: [], reusedWith: 0) })
            group(t("Weak passwords"), items(.weak))
            group(t("Reused passwords"), items(.reused))
            group(t("Unsecured websites"), items(.unsecured), fixable: false)
            group(t("Two-factor available"), items(.noTwoFactor), fixable: false)
            // Not while the breach check runs or after it failed: it hasn't said so yet.
            if model.watch.isEmpty && breachedItems.isEmpty && !(breachCheck && (checking || breachError != nil)) {
                Section {
                    Label("Nothing to fix. Nice.", systemImage: "checkmark.shield").foregroundStyle(Palette.accent)
                }
                .listRowBackground(Palette.surface)
            }
        }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Watchtower")
        .task { if breachCheck && model.breached.isEmpty { check() } }
    }

    private var breachNote: Text {
        Text("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this device, never the password.")
    }

    private func stat(_ label: String, _ n: Int?) -> some View {
        VStack(spacing: 2) {
            Text(n.map(String.init) ?? "–").font(.title2.weight(.semibold).monospacedDigit()).foregroundStyle((n ?? 0) > 0 ? Palette.warn : Palette.fg)
            Text(label).font(.caption).foregroundStyle(Palette.muted)
        }
        .frame(maxWidth: .infinity, minHeight: 64)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func group(_ title: String, _ list: [WatchItem], fixable: Bool = true) -> some View {
        if !list.isEmpty {
            Section(title) {
                ForEach(list, id: \.id) { w in
                    let ref = ItemRef(account: w.accountId, vault: w.vaultId, item: w.id)
                    HStack {
                        Group {
                            if !split {
                                NavigationLink(value: ref) { row(w) }
                            } else {
                                Button { model.nav = .all; model.selection = ref.id } label: { row(w) }.buttonStyle(.plain)
                            }
                        }
                        if fixable && model.canEdit(ref) {
                            Button("Change") { fix(ref) }.buttonStyle(.borderless).font(.subheadline)
                        }
                    }
                    .listRowBackground(Palette.surface)
                }
            }
        }
    }

    private func row(_ w: WatchItem) -> some View {
        HStack(spacing: 12) {
            Monogram(title: w.title, size: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(itemTitle: w.title).foregroundStyle(Palette.fg)
                Text(w.reusedWith > 0 ? t("Used in {n} other items", n: Int(w.reusedWith)) : w.subtitle).font(.caption).foregroundStyle(Palette.muted)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 48)
        .contentShape(Rectangle())
    }

    /// Open the site and the item in edit mode with a fresh password. Leaving for
    /// the site can lock the app, so the new password is first kept in the item's
    /// history, in one save that leaves the current one as it is: the item keeps
    /// working, and a lock can't lose the new one.
    private func fix(_ ref: ItemRef) {
        guard !busy, let current = try? model.core.item(account: ref.account, vault: ref.vault, id: ref.item) else { return }
        var data = current
        data.password = generatePassword(recipe: .random(length: 20, digits: true, symbols: true))
        let site = data.urls.first.flatMap(webURL)
        busy = true
        Task {
            defer { busy = false }
            do {
                try await model.call { [pw = data.password] in try $0.keepPassword(account: ref.account, vault: ref.vault, id: ref.item, password: pw) }
            } catch {
                model.show(error)
                return
            }
            guard !model.locked else { return }
            model.reload()
            model.editor = EditorRequest(account: ref.account, vault: ref.vault, item: ref.item, data: data)
            if let site {
                #if os(iOS)
                _ = await UIApplication.shared.open(site)
                #else
                NSWorkspace.shared.open(site)
                #endif
            }
        }
    }

    private func check() {
        // Toggled off and on mid-check: the one running answers for both.
        guard !checking else { return }
        checking = true
        breachError = nil
        Task {
            defer { checking = false }
            do {
                try await model.runBreachCheck()
            } catch PlaintextError.Network {
                breachError = t("Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.")
            } catch {
                breachError = errorText(error)
            }
            // Turned off meanwhile.
            if !breachCheck { model.breached = [:] }
        }
    }
}

/// The inline Watchtower note on an item.
struct WatchBanner: View {
    let item: WatchItem
    var breached: UInt64?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let b = breached { Note(text: t("This password appeared in {n} data breaches. Change it.", n: Int(b))) }
            ForEach(item.findings, id: \.self) { f in
                switch f {
                case .weak: Note(text: t("This password is easy to guess. Change it."))
                case .reused: Note(text: t("This password is reused in {n} other items. Change it.", n: Int(item.reusedWith)))
                case .unsecured: Note(text: t("This website address doesn't use https."))
                case .noTwoFactor: Note(text: t("This site offers two-factor authentication. Add a one-time code."), icon: "lock.badge.clock")
                }
            }
        }
        .listRowBackground(Palette.surface)
    }
}

#if os(iOS)
import UIKit
#else
import AppKit
#endif
