import AuthenticationServices
import SwiftUI
import UniformTypeIdentifiers

/// Settings → Language (UI.md "Languages"): the system's language, or one chosen just for Plaintext, kept in the
/// app's own AppleLanguages as the system's per-app language is, so it applies when the app next opens.
struct LanguageSection: View {
    private static let key = "AppleLanguages"
    /// The app's own choice, not the system's list the same key also reads.
    private static var saved: String {
        // The system's per-app setting may write a regional tag (en-GB, de-AT): show the language it picks.
        let tag = (UserDefaults.standard.persistentDomain(forName: Bundle.main.bundleIdentifier ?? "")?[key] as? [String])?.first ?? ""
        return tag.isEmpty ? "" : Bundle.preferredLocalizations(from: languages.map(\.code), forPreferences: [tag]).first ?? ""
    }
    @State private var picked = LanguageSection.saved
    /// The language the app opened in, for the note that a change applies next time.
    private static let atLaunch = saved

    #if os(macOS)
    /// AppKit mirrors a Mac app for a right-to-left language only when the Mac itself speaks one, or with
    /// AppleTextDirection: keep it in step with the app's own language, here and at launch (a choice made in System
    /// Settings → Language & Region), for the next time the app opens.
    /// Called at launch first, which also pins `atLaunch` there.
    static func matchDirection() {
        _ = atLaunch
        // No choice of its own: the Mac's direction. A left-to-right one stays so on a right-to-left Mac.
        let k = "AppleTextDirection", lang = saved
        if lang.isEmpty { UserDefaults.standard.removeObject(forKey: k) } else { UserDefaults.standard.set(Locale.Language(identifier: lang).characterDirection == .rightToLeft, forKey: k) }
    }
    #endif

    var body: some View {
        Section {
            Picker("Language", selection: $picked) {
                Text("Same as this device").tag("")
                ForEach(languages, id: \.code) { Text(verbatim: $0.name).tag($0.code) }
            }
            .onChanged(of: picked) { _, l in
                if l.isEmpty { UserDefaults.standard.removeObject(forKey: Self.key) } else { UserDefaults.standard.set([l], forKey: Self.key) }
                #if os(macOS)
                Self.matchDirection()
                #endif
            }
        } footer: {
            if picked != Self.atLaunch { Text("Plaintext speaks it the next time it opens.") }
        }
    }
}

struct SettingsView: View {
    @EnvironmentObject var model: AppModel
    @AppStorage(Prefs.autoLockMinutes) private var autoLock = 10
    @AppStorage(Prefs.clipboardSeconds) private var clipboard = 90
    #if os(macOS)
    @AppStorage(Prefs.minimizeAfterCopy) private var minimizeAfterCopy = false
    @AppStorage(Prefs.stepAside) private var stepAside = true
    #endif
    @AppStorage(Prefs.biometrics) private var biometrics = true
    @AppStorage(Prefs.hideOnShare) private var hideOnShare = true
    @AppStorage(Prefs.linkPage) private var linkPage = defaultLinkPage()
    @AppStorage(Prefs.sortRecent) private var sortRecent = false
    @AppStorage(Prefs.siteIcons) private var siteIcons = true
    @AppStorage(AppGroup.offerLogins, store: AppGroup.defaults) private var offerLogins = true
    @AppStorage(AppGroup.signInAutomatically, store: AppGroup.defaults) private var signInAutomatically = true
    @AppStorage(AppGroup.newExactKey, store: AppGroup.defaults) private var newExact = true
    @State private var adding = false
    @State private var autoFillOn: Bool?
    @Environment(\.scenePhase) private var phase
    @State private var importing = false
    @State private var exporting = false
    /// Each server's version (`/v1/info`), by address.
    @State private var serverVersions: [String: String] = [:]
    @State private var checked: Set<String> = []

    var body: some View {
        Form {
            Section("Accounts") {
                ForEach(model.known) { k in
                    NavigationLink { AccountSettings(known: k) } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(k.username).foregroundStyle(Palette.fg)
                                Text(k.host).font(.caption.monospaced()).foregroundStyle(Palette.muted)
                            }
                            Spacer()
                            if model.account(k.id) == nil { Text("Locked").font(.caption).foregroundStyle(Palette.warn) }
                            if model.account(k.id)?.pending == true { Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(Palette.muted).accessibilityLabel("Changes waiting to sync") }
                        }
                    }
                }
                Button { adding = true } label: { Label("Add account", systemImage: "plus") }
            }
            Section {
                Picker("Auto-lock", selection: $autoLock) {
                    Text("Immediately").tag(0)
                    Text("After 1 minute").tag(1)
                    Text("After 5 minutes").tag(5)
                    Text("After 10 minutes").tag(10)
                    Text("After 1 hour").tag(60)
                    Text("After 8 hours").tag(480)
                    Text("When this device locks").tag(Prefs.onDeviceLock)
                }
                .onChanged(of: autoLock) { _, _ in Prefs.shareWithExtensions() }
                if Biometrics.available {
                    Toggle(t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback]), isOn: $biometrics)
                        .onChanged(of: biometrics) { _, _ in model.biometricsChanged() }
                }
                Picker("Clear copied secrets", selection: $clipboard) {
                    Text("After 30 seconds").tag(30)
                    Text("After 90 seconds").tag(90)
                    Text("After 5 minutes").tag(300)
                }
                .onChanged(of: clipboard) { _, _ in Prefs.shareWithExtensions() }
                #if os(macOS)
                Toggle(isOn: $minimizeAfterCopy) {
                    Text("Minimize after copying")
                    Text("After you use a copy button, Plaintext minimizes, so you can paste right away. Pressing the field itself only copies.")
                }
                Toggle(isOn: $stepAside) {
                    Text("Return to the browser after unlocking")
                    Text("When you unlock Plaintext for the browser extension, its window goes out of the way by itself.")
                }
                #endif
                Toggle("Hide while sharing the screen", isOn: $hideOnShare)
                NavigationLink("Generator history") { GeneratorHistory() }
                Button("Lock now") { model.lock() }
            } header: {
                Text("Security")
            } footer: {
                Text("Plaintext also locks when this device locks.")
            }
            Section {
                if autoFillOn == true {
                    LabeledContent("AutoFill", value: t("On"))
                } else {
                    if #available(iOS 17, *) {
                        Button {
                            Task {
                                await AutoFillStore.turnOn()
                                autoFillOn = await AutoFillStore.isOn()
                                model.reload()
                            }
                        } label: { Label("Use Plaintext for AutoFill", systemImage: "key.viewfinder") }
                    } else {
                        Label("In the Settings app, open Passwords → Password Options and turn on Plaintext.", systemImage: "key.viewfinder")
                    }
                }
            } header: {
                Text("AutoFill")
            } footer: {
                VStack(alignment: .leading, spacing: 8) {
                    Text(t("Fill passwords and passkeys in Safari and other apps after you unlock with {name}. It needs “{unlock}” on.", ["name": Biometrics.name ?? Biometrics.fallback, "unlock": t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])]))
                    if !passkeysWork { Text(passkeyNote) }
                }
            }
            // Turned on in the system's settings meanwhile.
            .task(id: phase) { autoFillOn = await AutoFillStore.isOn() }
            #if os(macOS)
            QuickAccessSection()
            PairedClientsSection()
            SSHAgentSection()
            // Safari has no settings page of its own (extension/lib/auto.js).
            Section {
                Toggle(isOn: $offerLogins) {
                    Text("Offer your logins and cards in forms")
                    Text("A small list opens under a site’s login field. Pick a login and Plaintext fills it and signs in, through every step of the sign-in.")
                    Text("In a payment form it lists your cards when you click into a card field. Pick one and Plaintext fills it in.")
                }
                Toggle(isOn: $signInAutomatically) {
                    Text("Sign in automatically")
                    Text("When a page has one login saved for it, Plaintext fills it and signs in as the page opens. With several, it asks which one. If the page comes back to its login form, it stops and asks.")
                }
            } header: {
                Text("Signing in on websites")
            } footer: {
                Text("For Plaintext in Safari. Other browsers have these in the extension’s own settings.")
            }
            #endif
            Section("Items") {
                Toggle("Sort by recently changed", isOn: $sortRecent).onChanged(of: sortRecent) { _, _ in model.reload() }
                Toggle(isOn: $newExact) {
                    Text("New logins fill only on their subdomain")
                    Text("You can change it for each login. Logins you already have stay as they are.")
                }
                .onChanged(of: newExact) { _, _ in AppGroup.applyNewExact() }
                Toggle(isOn: $siteIcons) {
                    Text("Website icons")
                    Text("Get each site's icon from the site. Those sites, and your network, can see which ones you have accounts with.")
                }
                .onChanged(of: siteIcons) { _, on in model.useSiteIcons(on) }
                Button { importing = true } label: { Label("Import from 1Password, Bitwarden, CSV or Credential Exchange", systemImage: "square.and.arrow.down") }
                Button { Task { if await model.confirmOwner(reason: t("export your vaults to a file")), !model.locked { exporting = true } } } label: { Label("Export to a Bitwarden file", systemImage: "square.and.arrow.up") }
                NavigationLink { VaultsView() } label: { Label("Vaults and sharing", systemImage: "person.2") }
                NavigationLink { AgentsView() } label: { Label("Agents", systemImage: "cpu") }
            }
            Section {
                TextField("Link page", text: $linkPage).plainInput().font(.body.monospaced())
                if linkPage != defaultLinkPage() { Button("Use getplaintext.org") { linkPage = defaultLinkPage() } }
            } header: {
                Text("Share links")
            } footer: {
                Text("The page that opens shared links. If you host your own copy, put its address here; never host it on your vault server.")
            }
            LanguageSection()
            Section {
                LabeledContent("Version", value: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "")
                ForEach(servers, id: \.self) { s in
                    LabeledContent(servers.count > 1 ? t("Server {host}", ["host": host(of: s)]) : t("Server version"), value: serverVersions[s] ?? (checked.contains(s) ? t("Not reachable") : t("Checking…")))
                }
                Button("Send feedback…") { Feedback.send(model) }
                Link("Source code", destination: URL(string: "https://github.com/backmeupplz/plaintext")!)
                Link("getplaintext.org", destination: URL(string: "https://getplaintext.org")!)
            } header: {
                Text("About")
            } footer: {
                Text("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.")
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        .navigationTitle("Settings")
        .sheet(isPresented: $adding) {
            Onboarding(adding: true) { adding = false }
                #if os(macOS)
                .frame(width: 520, height: 640)
                #endif
        }
        // Into starts on the vault in view, as from the list.
        .sheet(isPresented: $importing) { ImportView(shown: model.vaultInView) }
        .sheet(isPresented: $exporting) { ExportView() }
        .task(id: servers) {
            // A retry says "Checking…" again while it runs.
            checked = []
            await withTaskGroup(of: (String, String?).self) { g in
                for s in servers where serverVersions[s] == nil {
                    g.addTask { (s, try? await Task.detached { try serverInfo(server: s) }.value.version) }
                }
                for await (s, v) in g {
                    // A newer run took over: this one's failures aren't its answer.
                    if Task.isCancelled { return }
                    serverVersions[s] = v
                    checked.insert(s)
                }
            }
        }
    }

    private var servers: [String] { Array(Set(model.known.map(\.server))).sorted() }

    private func host(of server: String) -> String { server.components(separatedBy: "://").last ?? server }
}

#if os(macOS)
/// Quick Access's shortcut, and what closing the main window does (QuickAccess.swift).
struct QuickAccessSection: View {
    @AppStorage(Prefs.quickAccessKey) private var key = "⇧⌘Space"
    @AppStorage(Prefs.keepRunning) private var keepRunning = true
    @AppStorage(Prefs.lockOnClose) private var lockOnClose = false
    /// `HotKey.taken`, read again after each change.
    @State private var taken = HotKey.taken

    var body: some View {
        Section {
            Picker("Shortcut", selection: $key) {
                ForEach(HotKey.choices, id: \.name) { Text(verbatim: $0.name).tag($0.name) }
                Text("None").tag(HotKey.off)
            }
            .onChanged(of: key) { _, _ in
                HotKey.apply()
                taken = HotKey.taken
            }
            Toggle(isOn: $keepRunning) {
                Text("Keep running in the background")
                Text("When its window closes, Plaintext stays in the menu bar, for Quick Access and the browser extension.")
            }
            Toggle(isOn: $lockOnClose) {
                Text("Lock when the window closes")
                Text("Off, Plaintext stays unlocked in the menu bar until the idle time or a screen lock, so your browser keeps filling.")
            }
            .disabled(!keepRunning)
        } header: {
            Text("Quick Access")
        } footer: {
            Text(footer)
        }
    }

    private var footer: String {
        let what = t("A small search window over your unlocked vaults. It types a login into the app you were in, or copies its username, password or one-time code.")
        let how = !HotKey.choices.contains(where: { $0.name == key }) ? (keepRunning ? t("Open Quick Access from Plaintext's icon in the menu bar.") : "")
            : taken ? t("Another app already uses {keys}, so pick another shortcut or open Quick Access from Plaintext's icon in the menu bar.", ["keys": key])
            : t("Press {keys} in any app to open Quick Access.", ["keys": key])
        return how.isEmpty ? what : what + "\n\n" + how
    }
}
#endif

/// An open account whose Secret Key the keychain no longer has.
private let lostSecretKey = t("This device lost its copy of the Secret Key. Sign in to this account again with Add account in Settings, using your Emergency Kit or a code from another device. You don't need to sign out first.")

struct AccountSettings: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    @State private var sessions: [SessionData] = []
    @State private var users: [UserData] = []
    @State private var invite: String?
    @State private var deviceCode: String?
    @State private var kit: Data?
    @State private var savingKit = false
    @State private var largeKey: String?
    @State private var lostKey = false
    @State private var changing = false
    @State private var confirmSignOut = false
    @State private var deleting = false
    /// Someone in People being disabled (asked first) or deleted.
    @State private var disabling: UserData?
    @State private var deletingUser: UserData?
    @State private var password = ""
    @State private var busy = false
    /// An unlock waiting for the account's security key, since this lock generation.
    @State private var keyGen: Int?
    /// That unlock's approval page: the key step shows only while that sign-in waits.
    @State private var keyOwn: String?
    /// The devices and people loading as the screen opens (apart from `busy`, which guards the buttons).
    @State private var loading = false

    private var info: AccountInfo? { model.account(known.id) }
    @State private var open = false
    /// A link to pay outside the app (`mayLinkOut`).
    @State private var linkOut = false
    /// The server has teams, or couldn't say (the Team screen shows why, with Try again).
    @State private var teams = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Username", value: known.username)
                LabeledContent("Server") { Text(known.server).font(.callout.monospaced()).textSelection(.enabled) }
                if let info {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Your fingerprint").font(.caption).foregroundStyle(Palette.muted)
                        Text(info.fingerprint).font(.callout.monospaced()).textSelection(.enabled)
                    }
                    if info.admin { Label("Server admin", systemImage: "person.badge.shield.checkmark").foregroundStyle(Palette.muted) }
                }
            }
            if let plan = info?.plan {
                Section {
                    LabeledContent("Plan", value: planText(plan))
                    if sellsInApp && !plan.apple.isEmpty { AppStoreRows(plan: plan) }
                    if let url = outsideLink(plan.checkout, linkOut: linkOut) {
                        Link(destination: url) { Label(t("Subscribe at {host}", ["host": url.host() ?? ""]), systemImage: "creditcard") }
                    }
                    // Stripe's portal only where linking out is allowed, like Subscribe.
                    if let url = outsideLink(plan.manage, linkOut: plan.billed != "stripe" || linkOut) {
                        Link(destination: url) { Label("Manage subscription", systemImage: "creditcard") }
                    }
                } footer: {
                    if plan.lapsed {
                        Text("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this device until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.")
                    }
                }
                .task { linkOut = await mayLinkOut() }
            }
            if info != nil && teams {
                Section {
                    NavigationLink { TeamView(known: known) } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Team").foregroundStyle(Palette.fg)
                            Text("Pay for your family or team").font(.caption).foregroundStyle(Palette.muted)
                        }
                    }
                }
            }
            if info == nil {
                Section("Locked") {
                    if let g = keyGen, model.keyPage != nil, model.keyPage == keyOwn {
                        KeyStepView { r in
                            model.unlocked(known, r, since: g)
                            Task { await load() }
                        }
                    } else {
                        SecureField("Password", text: $password).onSubmit(unlock)
                        Button(action: unlock) {
                            Busy(busy, t("Unlocking"), small: true) { Text("Unlock") }
                        }
                        .disabled(password.isEmpty || busy)
                    }
                }
            } else {
                Section {
                    // Each shows the Secret Key, so each asks for the owner first, as an unlocked device may not be with them.
                    Button {
                        owner(t("show a code with your Secret Key")) { sk in
                            do { deviceCode = try model.core.addDeviceCode(account: known.id, secretKey: sk) } catch { model.show(error) }
                        }
                    } label: {
                        Label("Add a device", systemImage: "qrcode")
                    }
                    Button {
                        owner(t("show your Emergency Kit")) { kit = EmergencyKit.pdf(secretKey: $0, server: known.server, username: known.username) }
                    } label: { Label("Emergency Kit", systemImage: "doc.text") }
                    Button {
                        owner(t("copy your Emergency Kit")) { model.copy(EmergencyKit.text(secretKey: $0, server: known.server, username: known.username), what: t("Emergency Kit")) }
                    } label: { Label("Copy the kit as text", systemImage: "doc.on.doc") }
                    Button { owner(t("show your Secret Key")) { largeKey = $0 } } label: { Label("Secret Key in large type", systemImage: "textformat.size") }
                    if let kit {
                        Button { savingKit = true } label: { Label("Save the kit as PDF", systemImage: "square.and.arrow.down") }
                            .kitExporter(isPresented: $savingKit, pdf: kit, username: known.username)
                        Button { EmergencyKit.print(kit) } label: { Label("Print the kit", systemImage: "printer") }
                    }
                    Button { if secretKey() != nil { changing = true } } label: { Label("Change password", systemImage: "key") }
                }
                Section {
                    NavigationLink { LinksView(account: known.id) } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Share links").foregroundStyle(Palette.fg)
                            Text("See the ones you made, and delete them").font(.caption).foregroundStyle(Palette.muted)
                        }
                    }
                }
                SigninKeysSection(known: known)
                Section("Devices") {
                    ForEach(sessions, id: \.id) { s in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(s.device).foregroundStyle(Palette.fg)
                                Text(s.current ? t("This device") : t("Since {date}", ["date": date(seconds: s.created)])).font(.caption).foregroundStyle(Palette.muted)
                            }
                            Spacer()
                            if !s.current {
                                Button("Sign out", role: .destructive) { end(s) }.buttonStyle(.borderless).disabled(busy)
                            }
                        }
                    }
                }
                if info?.admin == true || open {
                    Section {
                        Button { makeInvite() } label: { Label("Invite someone", systemImage: "person.badge.plus") }.disabled(busy)
                        if let invite {
                            QRImage(text: invite).frame(maxWidth: 200).frame(maxWidth: .infinity)
                            Text(invite).font(.caption.monospaced())
                            ShareLink(item: invite) { Label("Share invite", systemImage: "square.and.arrow.up") }
                            Button { model.copy(invite, what: t("Invite")) } label: { Label("Copy invite", systemImage: "doc.on.doc") }
                        }
                        if info?.admin == true {
                            ForEach(users.filter { $0.username != known.username }, id: \.username) { u in
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(u.username).foregroundStyle(u.disabled ? Palette.muted : Palette.fg)
                                        if u.isAgent { Text(t("agent of {name}", ["name": u.owner ?? ""])).font(.caption).foregroundStyle(Palette.muted) }
                                        if u.disabled { Text("Disabled").font(.caption).foregroundStyle(Palette.muted) }
                                    }
                                    Spacer()
                                    if u.disabled {
                                        Button("Enable") { enable(u.username) }.buttonStyle(.borderless).fixedSize().disabled(busy)
                                            .accessibilityLabel(t("Enable {name}", ["name": u.username]))
                                        Button("Delete", role: .destructive) { if secretKey() != nil { deletingUser = u } }.buttonStyle(.borderless).fixedSize().disabled(busy)
                                            .accessibilityLabel(t("Delete {name}", ["name": u.username]))
                                    } else {
                                        Button("Disable", role: .destructive) { disabling = u }.buttonStyle(.borderless).fixedSize().disabled(busy)
                                            .accessibilityLabel(t("Disable {name}", ["name": u.username]))
                                    }
                                }
                            }
                        }
                    } header: {
                        Text("People")
                    } footer: {
                        Text("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other.")
                    }
                }
            }
            Section {
                Button("Sign out of this account", role: .destructive) { confirmSignOut = true }
                if info != nil {
                    Button("Delete account", role: .destructive) { if secretKey() != nil { deleting = true } }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        // Loading, ending a session, inviting or disabling someone (the password unlock has its own).
        .overlay { if (busy || loading) && info != nil { Pending() } }
        .navigationTitle(known.name)
        .inlineTitle()
        // The devices and people come from the server.
        .task {
            loading = true
            await load()
            loading = false
        }
        .sheet(isPresented: Binding(get: { deviceCode != nil }, set: { if !$0 { deviceCode = nil } })) { AddDeviceSheet(known: known, code: deviceCode ?? "") }
        .sheet(isPresented: $changing) { ChangePassword(known: known) }
        // Deleted: this screen has nothing left to show.
        .sheet(isPresented: $deleting, onDismiss: { if model.known(known.id) == nil { dismiss() } }) { DeleteAccount(known: known) }
        .sheet(isPresented: Binding(get: { deletingUser != nil }, set: { if !$0 { deletingUser = nil } }), onDismiss: { Task { await load() } }) {
            if let u = deletingUser { DeleteUser(known: known, user: u) }
        }
        .sheet(isPresented: Binding(get: { largeKey != nil }, set: { if !$0 { largeKey = nil } })) { LargeType(text: largeKey ?? "") }
        .confirmationDialog(t("Disable {name}?", ["name": disabling?.username ?? ""]), isPresented: Binding(get: { disabling != nil }, set: { if !$0 { disabling = nil } }), titleVisibility: .visible, presenting: disabling) { u in
            Button("Disable", role: .destructive) { disable(u.username) }
        } message: { u in
            Text(u.isAgent ? t("The agent can’t sign in any more. You can enable it again here, or delete it.")
                : t("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.") + "\n\n"
                    + t("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."))
        }
        .alert("No Secret Key", isPresented: $lostKey) {} message: { Text(lostSecretKey) }
        .confirmationDialog(t("Sign out of {name}?", ["name": known.name]), isPresented: $confirmSignOut, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) {
                model.signOut(known.id)
                dismiss()
            }
        } message: {
            Text("This device forgets the account and its copies. You'll need your Emergency Kit to sign in again.")
        }
    }

    /// "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026".
    private func planText(_ p: PlanInfo) -> String {
        // The plans' names, for the catalog: t("Trial"), t("Personal"), t("Team")
        let name = t(p.name.prefix(1).uppercased() + p.name.dropFirst())
        guard let until = p.until else { return name }
        let day = Date(timeIntervalSince1970: Double(until)).formatted(date: .abbreviated, time: .omitted)
        return p.lapsed ? t("{plan}, ended {date}", ["plan": name, "date": day]) : t("{plan}, until {date}", ["plan": name, "date": day])
    }

    /// The Secret Key this device keeps, or a message that it's gone (here: the
    /// app's banner doesn't show in the Mac's Settings window).
    private func secretKey() -> String? {
        if let sk = Keychain.secretKey(for: known) { return sk }
        lostKey = true
        return nil
    }

    /// The Secret Key, after the owner's check (Face ID, Touch ID or the passcode), for `then`.
    private func owner(_ reason: String, then: @escaping (String) -> Void) {
        guard secretKey() != nil else { return }
        Task {
            // Read again after the prompt: the app may have locked meanwhile.
            guard await model.confirmOwner(reason: reason), !model.locked, let sk = secretKey() else { return }
            then(sk)
        }
    }

    private func load() async {
        guard info != nil else { return }
        let server = known.server
        // Only whether to offer invites: unreachable, the lists below say so.
        open = (try? await Task.detached { try serverInfo(server: server) }.value)?.open ?? false
        // Not an empty list: that would read as no other devices.
        do {
            sessions = try await model.call { [known] in try $0.sessions(account: known.id) }
            if info?.admin == true { users = try await model.call { [known] in try $0.users(account: known.id) } }
        } catch { model.show(error) }
        do { teams = try await model.call { [known] in try $0.team(account: known.id) } != nil } catch { teams = true }
    }

    private func unlock() {
        guard !password.isEmpty, !busy else { return }
        busy = true
        let pw = password
        Task {
            defer { busy = false }
            do {
                try await model.unlock(known, password: pw)
                password = ""
                await load()
            } catch PlaintextError.KeyNeeded {
                keyGen = model.lockGen
                keyOwn = model.keyPage
                password = ""
            } catch { model.show(error) }
        }
    }

    private func end(_ s: SessionData) {
        run { [known] in
            try await model.call { try $0.endSession(account: known.id, id: s.id) }
            await load()
        }
    }

    private func makeInvite() {
        run { [known] in invite = try await model.call { try $0.invite(account: known.id) } }
    }

    private func disable(_ u: String) {
        run { [known] in
            try await model.call { try $0.disableUser(account: known.id, username: u) }
            await load()
        }
    }

    private func enable(_ u: String) {
        run { [known] in
            try await model.call { try $0.enableUser(account: known.id, username: u) }
            model.flash(t("{name} can sign in again.", ["name": u]))
            await load()
        }
    }

    /// One server call at a time, with the spinner up meanwhile.
    private func run(_ work: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do { try await work() } catch { model.show(error) }
        }
    }
}

/// Add a device, either way round: scan the code a new device shows (DESIGN "Signing in by showing a code"), or show
/// this one's sign-in code (server, username and Secret Key) for the new one to scan.
struct AddDeviceSheet: View {
    @EnvironmentObject var model: AppModel
    let known: KnownAccount
    let code: String
    @Environment(\.dismiss) private var dismiss
    @State private var shown = false
    @State private var scanning = false
    /// The scanned code's request, asked about once the scanner has gone (an alert over a closing sheet can be lost).
    @State private var scanned: PairingAsk?
    @State private var ask: PairingAsk?
    @State private var answering = false
    @State private var error: String?
    #if os(iOS)
    @State private var captured = UIScreen.main.isCaptured
    #else
    private let captured = false
    #endif

    var body: some View {
        NavigationStack {
            VStack(spacing: 20) {
                Text("On the new device, choose Sign in, then Show a code to scan, and scan it here.")
                    .foregroundStyle(Palette.muted)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                Button { scanned = nil; error = nil; scanning = true } label: {
                    Busy(answering) { Label("Scan a code on the new device", systemImage: "qrcode.viewfinder") }.tint(Palette.accentFg)
                }
                .buttonStyle(PrimaryButtonStyle(busy: answering))
                .frame(maxWidth: 260)
                .disabled(answering)
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                Text("Or show this device's code. On the new one, choose Scan your Emergency Kit or another device.\n\nThat code holds your Secret Key, so only show it to your own devices.")
                    .foregroundStyle(Palette.muted)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                if captured {
                    Note(text: t("The code stays hidden while your screen is recorded or shared."), icon: "eye.slash")
                } else if shown {
                    // It holds the Secret Key: shown for a minute at a time.
                    QRImage(text: code).frame(maxWidth: 260)
                        .task {
                            try? await Task.sleep(for: .seconds(60))
                            shown = false
                        }
                    Text("Scan this only with the Plaintext app. It holds your Secret Key.")
                        .font(.callout.weight(.semibold))
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Button("Show the code") { shown = true }.buttonStyle(SecondaryButtonStyle()).frame(maxWidth: 260)
                }
                Spacer()
            }
            .padding(24)
            .background(Palette.bg)
            #if os(iOS)
            .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in captured = UIScreen.main.isCaptured }
            #else
            .background(NoCapture())
            #endif
            .navigationTitle("Add a device")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .sheet(isPresented: $scanning, onDismiss: { (ask, scanned) = (scanned, nil) }) {
                CodeScanner(title: t("Scan the new device’s code"), prompt: t("On the new device, choose Sign in, then Show a code to scan.")) { c in
                    guard isPairingCode(code: c) else { return t("That isn't a code from a new device's sign-in screen.") }
                    do {
                        scanned = try await model.call { [known] in try $0.pairingRequest(account: known.id, code: c) }
                        return nil
                    } catch { return errorText(error) }
                }
            }
            .alert(
                t("Sign in {device} as {name}?", ["device": ask?.device() ?? "", "name": known.name]),
                isPresented: Binding(get: { ask != nil }, set: { if !$0 { ask = nil } }),
                presenting: ask
            ) { a in
                Button("Sign it in") { answer(a) }
                Button("Cancel", role: .cancel) {}
            } message: { a in
                Text(t("Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.") + (a.ip().isEmpty ? "" : " " + t("It asked from {ip}.", ["ip": a.ip()])))
            }
        }
        #if os(macOS)
        .frame(width: 420, height: 480)
        #endif
    }
}

extension AddDeviceSheet {
    private func answer(_ a: PairingAsk) {
        error = nil
        guard let sk = Keychain.secretKey(for: known) else { return error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.") }
        answering = true
        Task {
            defer { answering = false }
            guard await model.confirmOwner(reason: t("Sign in {device}", ["device": a.device()])), !model.locked else { return }
            do {
                try await model.call { try $0.answerPairing(ask: a, secretKey: sk) }
                // The toast shows under this sheet: close it first.
                dismiss()
                model.flash(t("{device} is signing in: type your password there", ["device": a.device()]))
            } catch { self.error = errorText(error) }
        }
    }
}

struct ChangePassword: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    @State private var old = ""
    @State private var new = ""
    @State private var reveal = false
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                SecureField("Current password", text: $old).textContentType(.password)
                Section {
                    HStack {
                        Group {
                            if reveal { RevealedPassword(title: t("New password"), text: $new).plainInput().font(.body.monospaced()) } else { SecureField("New password", text: $new) }
                        }
                        .textContentType(.oneTimeCode) // no "Strong Password" for the one to remember (Onboarding)
                        Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                            .buttonStyle(.borderless)
                            .foregroundStyle(Palette.muted)
                            .accessibilityLabel(reveal ? t("Hide password") : t("Show password"))
                        GenerateOne(scope: .account) {
                            new = $0
                            reveal = true
                        }
                    }
                    StrengthMeter(password: new)
                } footer: {
                    Text("Your other devices sign in again with the new password. Your Secret Key stays the same.")
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle("Change password")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(action: change) { Busy(busy, t("Changing"), small: true) { Text("Change") } }
                        .disabled(busy || old.isEmpty || passwordStrength(password: new).level < 1)
                }
            }
        }
        // Not mid-change: whether it worked shows here.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 420, height: 360)
        #endif
    }

    private func change() {
        guard let sk = Keychain.secretKey(for: known) else { error = lostSecretKey; return }
        let (o, n) = (old, new)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { [known] in try $0.changePassword(account: known.id, secretKey: sk, oldPassword: o, newPassword: n) }
                model.flash(t("Password changed"))
                // The signup login isn't edited automatically (#1248).
                model.banner = t("If your Account vault has a login for this Plaintext account, update its password there too.")
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// Deletes the account on its server for good, as `plaintext account delete` does
/// (DESIGN "Deleting an account"), then forgets it on this device.
struct DeleteAccount: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    @State private var password = ""
    @State private var limited = false
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(t("This deletes {account} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.", ["account": known.name]))
                    if let plan = model.account(known.id)?.plan {
                        switch plan.billed {
                        case "play": Text("Its plan ends with it, but its Google Play subscription doesn't: cancel it first under Manage subscription, or it keeps renewing.")
                        case "apple": Text("Its plan ends with it, but its App Store subscription doesn't: cancel it first under Manage subscription, or it keeps renewing.")
                        default: Text("Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with.")
                        }
                    }
                    if limited {
                        Text("A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this device can open it: then your account can't be deleted until one of them has room or you remove them.")
                            .foregroundStyle(Palette.muted)
                    }
                }
                Section {
                    SecureField("Password", text: $password).textContentType(.password).onSubmit(delete)
                } footer: {
                    Text("Enter this account's password to confirm.")
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle("Delete account")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(role: .destructive, action: delete) { Busy(busy, t("Deleting"), small: true) { Text("Delete") } }
                        .disabled(busy || password.isEmpty)
                }
            }
            .task { limited = (try? await model.call { [known] in try $0.storageLimited(account: known.id) }) ?? false }
        }
        // Not mid-deletion: whether it worked shows here.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 440, height: 420)
        #endif
    }

    private func delete() {
        guard !password.isEmpty, !busy else { return }
        guard let sk = Keychain.secretKey(for: known) else { error = lostSecretKey; return }
        let pw = password
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { [known] in try $0.deleteAccount(account: known.id, secretKey: sk, password: pw) }
                model.signOut(known.id, deleted: true)
                model.flash(t("Deleted {name}", ["name": known.name]))
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// The admin deletes someone's disabled account for good (UI.md "People"), with the admin's own password.
struct DeleteUser: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    let user: UserData
    @State private var password = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(user.isAgent ? t("This deletes the agent {name} for good, so its key never works again. Nobody can undo this.", ["name": user.username])
                        : t("This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.", ["name": user.username]))
                }
                Section {
                    SecureField("Password", text: $password).textContentType(.password).onSubmit(delete)
                } footer: {
                    Text(t("Enter your own password, the one for {name}, to confirm.", ["name": known.username]))
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle(t("Delete {name}?", ["name": user.username]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(role: .destructive, action: delete) { Busy(busy, t("Deleting"), small: true) { Text("Delete") } }
                        .disabled(busy || password.isEmpty)
                }
            }
        }
        // Not mid-deletion: whether it worked shows here.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 440, height: 360)
        #endif
    }

    private func delete() {
        guard !password.isEmpty, !busy else { return }
        guard let sk = Keychain.secretKey(for: known) else { error = lostSecretKey; return }
        let pw = password
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { [known, user] in try $0.deleteUser(account: known.id, username: user.username, secretKey: sk, password: pw) }
                model.flash(t("Deleted {name}", ["name": user.username]))
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// Unencrypted Bitwarden JSON, like `plaintext export`.
struct ExportView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var vault = ""
    @State private var file: ExportFile?
    @State private var saved = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Export", selection: $vault) {
                        Text("Every vault").tag("")
                        ForEach(model.vaults.filter { $0.role != nil }, id: \.key) { v in
                            Text(model.accounts.count > 1 ? "\(vaultName(v.name)) (\(model.account(v.accountId)?.username ?? ""))" : vaultName(v.name)).tag(v.key)
                        }
                    }
                } footer: {
                    Text("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.")
                }
                Note(text: t("The file isn’t encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it."))
                if vault.isEmpty, !model.lockedAccounts.isEmpty {
                    Note(text: t("Locked accounts aren't in it: {names}. Unlock them first to include them.", ["names": model.lockedAccounts.map(\.name).joined(separator: ", ")]), icon: "lock")
                }
                if saved { Label("Saved.", systemImage: "checkmark.circle.fill").foregroundStyle(Palette.accent) }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle("Export")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(saved ? t("Done") : t("Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save file…") {
                        let p = vault.split(separator: "/").map(String.init)
                        (saved, error) = (false, nil)
                        do {
                            file = ExportFile(name: "", data: try model.core.exportItems(account: p.first, vault: p.last))
                        } catch { self.error = errorText(error) }
                    }
                    .disabled(model.accounts.isEmpty)
                }
            }
            .fileExporter(isPresented: Binding(get: { file != nil }, set: { if !$0 { file = nil } }), document: file, contentType: .json, defaultFilename: "Plaintext export") { r in
                file = nil
                switch r {
                case .success: (saved, error) = (true, nil)
                case .failure(let e as CocoaError) where e.code == .userCancelled: break
                case .failure(let e): error = errorText(e)
                }
            }
        }
        #if os(macOS)
        .frame(width: 480, height: 360)
        #endif
    }
}
