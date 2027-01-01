import SwiftUI

struct WatchtowerView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.split) private var split
    @AppStorage(Prefs.breachCheck) private var breachCheck = false
    @State private var checking = false
    /// Why the last breach check didn't finish.
    @State private var breachError: String?
    @State private var busy = false
    /// The group of copies whose Merge… is open.
    @State private var merging: Merging?

    private func items(_ f: Finding) -> [WatchItem] { model.watch.filter { $0.findings.contains(f) } }
    private var breachedItems: [ItemSummary] { model.allItems.filter { model.breached[$0.key] != nil } }

    private var breachKnown: Bool { breachCheck && !checking && model.breachCounted }

    var body: some View {
        ScrollViewReader { proxy in
            // Asked for on an item's page (*Show in Watchtower*), perhaps before this was ever on screen.
            // To the middle: at the top, a list's first row would push its name under the bar.
            lists { to in withAnimation { proxy.scrollTo(to, anchor: .center) } }
                .task(id: model.watchList) {
                    guard let f = model.watchList else { return }
                    try? await Task.sleep(for: .milliseconds(300)) // once it's laid out, and on a phone in view
                    guard !Task.isCancelled else { return }
                    model.watchList = nil
                    withAnimation { proxy.scrollTo(findingName(f), anchor: .center) }
                }
        }
    }

    private func lists(_ go: @escaping (String) -> Void) -> some View {
        // A count that brings its list into view. Not with none, or while it isn't known.
        func stat(_ label: String, _ n: Int?, _ list: String) -> some View {
            Button { go(list) } label: { tile(label, n) }.buttonStyle(.plain).allowsHitTesting((n ?? 0) > 0).accessibilityRemoveTraits((n ?? 0) > 0 ? [] : .isButton)
        }
        return List {
            Section {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 10)], spacing: 10) {
                    stat(t("Weak"), items(.weak).count, findingName(.weak))
                    stat(t("Reused"), items(.reused).count, findingName(.reused))
                    stat(t("Breached"), breachKnown ? breachedItems.count : nil, t("Breached"))
                    stat(t("Breached sites"), breachCheck && !checking && model.sitesKnown ? items(.breachedSite).count : nil, findingName(.breachedSite))
                    stat(t("Unsecured"), items(.unsecured).count, findingName(.unsecured))
                    stat(t("Expiring"), items(.expiring).count, findingName(.expiring))
                    stat(t("Duplicates"), items(.duplicate).count, findingName(.duplicate))
                    stat(t("No 2FA"), items(.noTwoFactor).count, findingName(.noTwoFactor))
                    stat(t("No passkey"), items(.passkeyAvailable).count, findingName(.passkeyAvailable))
                }
                .padding(.vertical, 6)
            }
            .listRowBackground(Color.clear)
            Section {
                Toggle("Check for breached passwords and sites", isOn: $breachCheck)
                    .onChanged(of: breachCheck) { _, on in if on { check() } else { model.forgetBreaches() } }
                if checking {
                    #if os(macOS)
                    Working(text: t("Checking…"))
                    #else
                    HStack { ProgressView().controlSize(.small); Text("Checking…").foregroundStyle(Palette.muted) }
                    #endif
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
            group(t("Breached"), breachedItems.map { s in WatchItem(accountId: s.accountId, vaultId: s.vaultId, id: s.id, title: s.title, subtitle: t("Seen in {n} breaches", n: Int(model.breached[s.key] ?? 0)), findings: [], reusedWith: 0, expires: 0, expired: false, breach: "", breachDay: 0, copies: 0) }, nil, .change)
            group(findingName(.breachedSite), items(.breachedSite), .breachedSite, .change, .dismiss)
            group(findingName(.weak), items(.weak), .weak, .change)
            reused
            group(findingName(.unsecured), items(.unsecured), .unsecured)
            group(findingName(.expiring), items(.expiring), .expiring, .dismiss)
            copies
            group(findingName(.noTwoFactor), items(.noTwoFactor), .noTwoFactor, .dismiss)
            group(findingName(.passkeyAvailable), items(.passkeyAvailable), .passkeyAvailable, .dismiss)
            // Not while the breach check runs or after it failed: it hasn't said so yet.
            if model.watch.isEmpty && breachedItems.isEmpty && !(breachCheck && (checking || breachError != nil)) {
                Section {
                    Label("Nothing to fix. Nice.", systemImage: "checkmark.shield").foregroundStyle(Palette.accent)
                }
                .listRowBackground(Palette.surface)
            }
            // Last, quietly: each with Show again (UI.md "Watchtower" → Dismissing).
            let off = model.dismissed.flatMap { w in w.findings.map { Off(item: w, finding: $0) } }
            if !off.isEmpty {
                Section(t("Dismissed")) {
                    ForEach(off) { o in line(o.item.ref, o.item.title, o.finding, sub: findingName(o.finding), [.showAgain]) }
                }
            }
            // The licence both lists ask for (CC BY 4.0).
            Section {
                VStack(alignment: .leading, spacing: 4) {
                    Text("The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0).").foregroundStyle(Palette.muted)
                    ForEach(["haveibeenpwned.com", "passkeys.2fa.directory"], id: \.self) { h in
                        if let url = URL(string: "https://\(h)") { Link(destination: url) { Text(verbatim: h) } }
                    }
                }
                .font(.footnote)
                .buttonStyle(.borderless)
            }
            .listRowBackground(Color.clear)
        }
        .sheet(item: $merging) { MergeSheet(of: $0) }
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Watchtower")
        .task { if breachCheck && (model.breached.isEmpty || !model.sitesKnown) { check() } }
    }

    private var breachNote: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this device, never the password.")
            Text("It also downloads Have I Been Pwned’s list of breached sites and compares it with your items here, so nobody learns which sites you use.")
        }
    }

    private func tile(_ label: String, _ n: Int?) -> some View {
        VStack(spacing: 2) {
            Text(n.map(String.init) ?? "–").font(.title2.weight(.semibold).monospacedDigit()).foregroundStyle((n ?? 0) > 0 ? Palette.warn : Palette.fg)
            Text(label).font(.caption).foregroundStyle(Palette.muted).multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity, minHeight: 64)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    /// A row's button: Change the password, or stop or start showing the finding.
    private enum Act { case change, dismiss, showAgain }

    /// Something dismissed on an item.
    private struct Off: Identifiable {
        let item: WatchItem
        let finding: Finding
        var id: String { "\(item.vaultId)/\(item.id)/\(finding)" }
    }

    @ViewBuilder
    private func group(_ title: String, _ list: [WatchItem], _ finding: Finding?, _ acts: Act...) -> some View {
        if !list.isEmpty {
            Section(title) {
                ForEach(list, id: \.id) { w in line(w.ref, w.title, finding, sub: subtitle(w, finding), acts) }
            }
            .id(title)
        }
    }

    /// The reused passwords, each with the items that have it, and Merge… for those that are one login.
    private var reused: some View {
        ForEach(Array(model.reused.enumerated()), id: \.element.items.first?.key) { n, g in
            Section {
                Text(t("Same password in {n} items", n: g.items.count)).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.muted)
                    .accessibilityAddTraits(.isHeader)
                    .listRowBackground(Palette.surface)
                ForEach(g.items, id: \.key) { i in line(i.ref, i.title, .reused, sub: model.secondary(i), [.change]) }
                if let first = g.same.first, g.same.allSatisfy({ model.canEdit($0.ref) }) {
                    merge(g.same, first.title).buttonStyle(.borderless).font(.subheadline).listRowBackground(Palette.surface)
                }
            } header: {
                if n == 0 { Text(findingName(.reused)) }
            }
            .id(n == 0 ? findingName(.reused) : "reused \(n)")
        }
    }

    private func merge(_ items: [ItemSummary], _ title: String) -> some View {
        Button("Merge…") { merging = model.merging(items.map(\.ref)) }
            .accessibilityLabel(t("Merge the copies of {title}", ["title": title.isEmpty ? t("Untitled") : title]))
    }

    /// The groups of copies, each with Merge… and Dismiss for all of it.
    @ViewBuilder
    private var copies: some View {
        ForEach(Array(model.duplicates.enumerated()), id: \.element.items.first?.id) { n, g in
            Section {
                ForEach(g.items, id: \.id) { i in
                    open(i.ref) { row(i.title, [i.subtitle, t("Changed {date}", ["date": day(i.updated / 1000)])].filter { !$0.isEmpty }.joined(separator: " · ")) }
                        .listRowBackground(Palette.surface)
                }
                if let first = g.items.first, model.canEdit(first.ref) {
                    let title = first.title.isEmpty ? t("Untitled") : first.title
                    HStack(spacing: 16) {
                        if g.items.allSatisfy({ $0.kind == first.kind }) {
                            merge(g.items, title)
                        }
                        Button("Dismiss") { model.dismiss(.duplicate, first.ref, ids: g.items.map(\.id), title: first.title, true) }
                            .help(t("Dismiss this for {title}", ["title": title]))
                        Spacer(minLength: 0)
                    }
                    .buttonStyle(.borderless)
                    .font(.subheadline)
                    .listRowBackground(Palette.surface)
                }
            } header: {
                if n == 0 { Text(findingName(.duplicate)) }
            }
            .id(n == 0 ? findingName(.duplicate) : "duplicate \(n)")
        }
    }

    /// Opens an item beside the lists, or over them on a phone.
    @ViewBuilder
    private func open(_ ref: ItemRef, @ViewBuilder label: () -> some View) -> some View {
        if !split {
            NavigationLink(value: ref) { label() }
        } else {
            Button { model.nav = .all; model.open(ref.id) } label: { label() }.buttonStyle(.plain)
        }
    }

    private func line(_ ref: ItemRef, _ name: String, _ finding: Finding?, sub: String, _ acts: [Act]) -> some View {
        HStack(spacing: 12) {
            open(ref) { row(name, sub) }
            if model.canEdit(ref) {
                let title = ["title": name.isEmpty ? t("Untitled") : name]
                ForEach(acts, id: \.self) { act in
                    switch act {
                    case .change: Button("Change") { fix(ref) }
                    case .dismiss:
                        Button("Dismiss") { if let finding { model.dismiss(finding, ref, title: name, true) } }
                            .help(finding == .noTwoFactor ? t("Stop suggesting two-factor for {title}", title) : t("Dismiss this for {title}", title))
                    case .showAgain:
                        Button("Show again") { if let finding { model.dismiss(finding, ref, title: name, false) } }
                            .help(finding == .noTwoFactor ? t("Suggest two-factor for {title} again", title) : t("Show this for {title} again", title))
                    }
                }
                .buttonStyle(.borderless)
                .font(.subheadline)
            }
        }
        .listRowBackground(Palette.surface)
    }

    private func subtitle(_ w: WatchItem, _ finding: Finding?) -> String {
        switch finding {
        case .expiring: w.expired ? t("Expired {date}", ["date": day(w.expires)]) : t("Expires {date}", ["date": day(w.expires)])
        case .breachedSite: "\(w.breach) · \(day(w.breachDay))"
        default: w.subtitle
        }
    }

    private func row(_ title: String, _ sub: String) -> some View {
        HStack(spacing: 12) {
            Monogram(title: title, size: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(itemTitle: title).foregroundStyle(Palette.fg)
                Text(sub).font(.caption).foregroundStyle(Palette.muted)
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
            model.editor = EditorRequest(account: ref.account, vault: ref.vault, item: ref.item, data: data, original: current)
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
                // Again if it was turned off and on while the list of sites came: that one wasn't kept.
                repeat { try await model.runBreachCheck() } while breachCheck && !model.sitesKnown && !model.locked
            } catch PlaintextError.Network {
                breachError = t("Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.")
            } catch {
                breachError = errorText(error)
            }
            // Turned off meanwhile.
            if !breachCheck { model.forgetBreaches() }
        }
    }
}

/// A finding that can be dismissed, as Watchtower's lists name it.
func findingName(_ f: Finding) -> String {
    switch f {
    case .breachedSite: t("Breached sites")
    case .expiring: t("Expired or expiring soon")
    case .duplicate: t("Duplicates")
    case .noTwoFactor: t("Two-factor available")
    case .passkeyAvailable: t("Passkey available")
    case .weak: t("Weak passwords")
    case .reused: t("Reused passwords")
    case .unsecured: t("Unsecured websites")
    }
}

/// Items to merge (`AppModel.merging`), for `sheet(item:)`.
struct Merging: Identifiable {
    let rows: [MergeRow]
    let passwordsDiffer: Bool
    let id = UUID()
}

/// Merge… (UI.md "Merging") for a group of copies or the selection: which one to keep, asked first, with who would see
/// something new in its vault. `opens`: the merged item is the one selected afterwards.
struct MergeSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let of: Merging
    var opens = false
    @State private var keep = 0
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            List {
                // Here, not on the banner, which this sheet covers.
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                Section {
                    ForEach(Array(of.rows.enumerated()), id: \.element.item.ref) { n, r in
                        Button { keep = n } label: {
                            HStack(spacing: 12) {
                                Image(systemName: keep == n ? "largecircle.fill.circle" : "circle").foregroundStyle(keep == n ? Palette.accent : Palette.muted)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(itemTitle: r.item.title).foregroundStyle(Palette.fg)
                                    Text(verbatim: about(r.item)).font(.caption).foregroundStyle(Palette.muted)
                                }
                                Spacer(minLength: 0)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(keep == n ? .isSelected : [])
                    }
                } header: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(t("Merge {n} items into one?", n: of.rows.count)).font(.title3.weight(.semibold)).foregroundStyle(Palette.fg)
                        Text("Which one do you want to keep?")
                    }
                }
                VStack(alignment: .leading, spacing: 8) {
                    let r = of.rows[keep]
                    if !r.readers.isEmpty {
                        Text(t("It stays in {vault}, so these people and agents will see everything in it: {names}", ["vault": vaultName(r.item.vaultName), "names": r.readers.joined(separator: ", ")])).foregroundStyle(Palette.fg)
                    }
                    Text("It gets everything the others have that it doesn’t. The others go to Recently Deleted.")
                    if of.passwordsDiffer { Text("Their passwords are different. The one you keep stays in use, and the others go to its password history.") }
                }
                .font(.footnote)
                .foregroundStyle(Palette.muted)
                .listRowBackground(Color.clear)
            }
            .disabled(busy)
            .overlay { if busy { Pending() } }
            .navigationTitle(t("Merge"))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) { Button("Merge", action: merge).disabled(busy) }
            }
        }
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 420, height: 400)
        #endif
    }

    /// Under an item's title: what it is, where it is and when it changed.
    private func about(_ i: ItemSummary) -> String {
        let account = model.accounts.count > 1 ? accountLabel(model.account(i.accountId)) : ""
        return [i.subtitle, vaultName(i.vaultName), account, t("Changed {date}", ["date": day(i.updated / 1000)])].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func merge() {
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let kept = of.rows[keep].item
                try await model.merge(of.rows.map(\.item).filter { $0.ref != kept.ref }, into: kept, opens: opens)
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// The inline Watchtower notes on an item. `onDismiss`: *Dismiss* on the notes that can be, where the item can be edited.
struct WatchBanner: View {
    @EnvironmentObject var model: AppModel
    let item: WatchItem?
    var breached: UInt64?
    var onDismiss: ((Finding) -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let b = breached { Note(text: t("This password appeared in {n} data breaches. Change it.", n: Int(b))) }
            if let item {
                ForEach(item.findings, id: \.self) { f in
                    switch f {
                    case .breachedSite: line(f, t("{site} had a data breach on {date}, after this password was set. Change it.", ["site": item.breach, "date": day(item.breachDay)]), nil)
                    case .weak: Note(text: t("This password is easy to guess. Change it."))
                    case .reused:
                        Note(text: t("This password is reused in {n} other items. Change it.", n: Int(item.reusedWith)))
                        others(f, model.reused.map(\.items), item.ref)
                    case .unsecured: Note(text: t("This website address doesn't use https."))
                    case .expiring:
                        line(f, item.expired ? t("This expired on {date}. Update it, or archive it if you don’t need it any more.", ["date": day(item.expires)]) : t("This expires on {date}.", ["date": day(item.expires)]), "calendar.badge.exclamationmark")
                    case .duplicate:
                        Note(text: t("This looks like a copy of {n} other items in this vault. Watchtower can merge them.", n: Int(item.copies)), icon: "doc.on.doc")
                        others(f, model.duplicates.map(\.items), item.ref)
                    case .noTwoFactor: line(f, t("This site offers two-factor authentication. Add a one-time code."), "lock.badge.clock")
                    case .passkeyAvailable: line(f, t("This site takes passkeys. You can make one in your account’s settings there."), "person.badge.key")
                    }
                }
            }
        }
        .listRowBackground(Palette.surface)
    }

    /// The items the one here shares a finding with, each opening, and the way to their list in Watchtower.
    @ViewBuilder
    private func others(_ f: Finding, _ groups: [[ItemSummary]], _ here: ItemRef) -> some View {
        ForEach((groups.first { $0.contains { $0.ref == here } } ?? []).filter { $0.ref != here }.prefix(5), id: \.key) { i in
            Button { model.show(item: i) } label: { ItemRow(item: i, vault: true) }.buttonStyle(.plain)
        }
        Button("Show in Watchtower") { model.watchList = f }
            .buttonStyle(.borderless)
            .frame(minHeight: 44)
    }

    /// A note with Dismiss.
    private func line(_ f: Finding, _ text: String, _ icon: String?) -> some View {
        HStack {
            if let icon { Note(text: text, icon: icon) } else { Note(text: text) }
            if let onDismiss {
                Spacer(minLength: 0)
                Button("Dismiss") { onDismiss(f) }
                    .buttonStyle(.borderless)
                    .help(f == .noTwoFactor ? t("Stop suggesting two-factor for this item, on every device") : t("Dismiss this for this item, on every device"))
            }
        }
    }
}

#if os(iOS)
import UIKit
#else
import AppKit
#endif
