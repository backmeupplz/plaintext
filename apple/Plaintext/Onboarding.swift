import SwiftUI

/// Welcome → Server → Create account → Emergency Kit → biometrics, or
/// Welcome → Server → username → Secret Key (scan or type) → password.
/// Also the *Add account* flow from Settings, and with `signIn` the lock
/// screen's sign-in, which starts at Server and leads to signing in, with
/// creating an account as the secondary choice there.
struct Onboarding: View {
    var adding = false
    var onDone: () -> Void = {}
    @EnvironmentObject var model: AppModel
    @StateObject private var flow: Flow

    init(adding: Bool = false, signIn: Bool = false, flow: Flow? = nil, onDone: @escaping () -> Void = {}) {
        self.adding = adding
        self.onDone = onDone
        _flow = StateObject(wrappedValue: flow ?? Flow(signIn: signIn))
    }

    var body: some View {
        NavigationStack(path: $flow.path) {
            Group {
                if flow.signInRoot {
                    ServerStep()
                        .frame(maxWidth: 520)
                        .frame(maxWidth: .infinity)
                        .background(Palette.bg.ignoresSafeArea())
                } else {
                    Welcome(adding: adding)
                }
            }
                .toolbar {
                    // A sheet (Add account, the lock screen's sign-in): a way out on the Mac too.
                    if adding { ToolbarItem(placement: .cancellationAction) { Button("Cancel", action: onDone) } }
                }
                .navigationDestination(for: Flow.Step.self) { step in
                    Group {
                        switch step {
                        case .server: ServerStep()
                        case .create: CreateStep()
                        case .kit: KitStep()
                        case .biometrics: BiometricsStep()
                        case .username: UsernameStep()
                        case .showCode: ShowCodeStep()
                        case .secretKey: SecretKeyStep()
                        case .password: PasswordStep()
                        }
                    }
                    .frame(maxWidth: 520)
                    .frame(maxWidth: .infinity)
                    .background(Palette.bg.ignoresSafeArea())
                }
        }
        .environmentObject(flow)
        .onAppear { flow.finish = onDone }
        // Closed before finishing (say, Add account cancelled on the kit step).
        .onDisappear {
            flow.closed = true
            model.settingUp = false
        }
    }
}

@MainActor
final class Flow: ObservableObject {
    enum Step: Hashable { case server, create, kit, biometrics, username, showCode, secretKey, password }
    enum Mode { case create, signIn }

    @Published var path: [Step] = []
    var mode = Mode.create
    /// The lock screen's sign-in: Server is the root, not a pushed step.
    let signInRoot: Bool

    init(signIn: Bool = false) { signInRoot = signIn }
    var finish: () -> Void = {}
    /// The sheet went away (cancelled, or a lock took it) with a sign-in under way.
    var closed = false
    @Published var useCloud = false
    @Published var custom = ""
    @Published var server = ""
    @Published var info: ServerInfo?
    @Published var username = ""
    @Published var password = ""
    @Published var invite = ""
    /// Show the invite field on an open server too.
    @Published var hasInvite = false
    @Published var secretKey = ""
    var signup: SignupResult?
    /// Saving the new account's login in its Account vault: whether the kit got
    /// attached, or why it failed.
    @Published var accountLogin: Result<Bool, Error>?
    /// The kit rendered for that login, reused by the kit step.
    var kitPDF: Data?
    var login: LoginResult?
    /// Bumped by each server check and whatever abandons one (Cancel, Back): a
    /// check that comes back after that is ignored.
    var serverCheck = 0
}

private struct StepPage<Content: View, Actions: View>: View {
    let title: String
    var subtitle: String?
    @ViewBuilder var content: Content
    @ViewBuilder var actions: Actions

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Text(title).font(.largeTitle.bold()).foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
                    if let subtitle { Text(subtitle).foregroundStyle(Palette.muted).fixedSize(horizontal: false, vertical: true) }
                    content
                }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollDismissesKeyboard(.interactively)
            VStack(spacing: 12) { actions }
                .padding(.horizontal, 24)
                .padding(.vertical, 16)
        }
        .inlineTitle()
    }
}

/// A labeled input in the onboarding style.
struct Field<Input: View>: View {
    let label: String
    var note: String?
    @ViewBuilder var input: Input

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.subheadline.weight(.medium)).foregroundStyle(Palette.muted)
            input
                .textFieldStyle(.plain)
                .padding(.horizontal, 12)
                .frame(minHeight: 48)
                .background(Palette.surface, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Palette.line))
            if let note { Text(note).font(.footnote).foregroundStyle(Palette.muted).fixedSize(horizontal: false, vertical: true) }
        }
    }
}

struct Welcome: View {
    var adding: Bool
    @EnvironmentObject var flow: Flow

    var body: some View {
        VStack(spacing: 20) {
            Spacer()
            Image(systemName: "lock.shield").font(.system(size: 44, weight: .light)).foregroundStyle(Palette.accent).accessibilityHidden(true)
            Wordmark(size: 40)
            Text(adding ? t("Add an account on any server: your family’s, your work’s, or Plaintext Cloud.") : t("Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext."))
                .font(.title3)
                .multilineTextAlignment(.center)
                .foregroundStyle(Palette.muted)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 420)
            Spacer()
            VStack(spacing: 12) {
                Button("Create account") {
                    flow.mode = .create
                    flow.path = [.server]
                }
                .buttonStyle(PrimaryButtonStyle())
                Button("Sign in") {
                    flow.mode = .signIn
                    flow.path = [.server]
                }
                .buttonStyle(SecondaryButtonStyle())
                if !adding { FeedbackLink().padding(.top, 8) }
            }
            .frame(maxWidth: 420)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg.ignoresSafeArea())
    }
}

struct ServerStep: View {
    @EnvironmentObject var flow: Flow
    @State private var busy = false
    /// The check has waited long enough to say so and offer to stop waiting.
    @State private var slow = false
    @State private var checking = ""
    @State private var error: String?
    @AppStorage(Prefs.recentServers) private var recentsRaw = ""
    private var recents: [String] { recentsRaw.split(separator: "\n").map(String.init).filter { $0 != cloudServer() } }

    private var ready: Bool { flow.useCloud || !flow.custom.trimmingCharacters(in: .whitespaces).isEmpty }

    private var insecure: Bool {
        !flow.useCloud && ((try? serverAddress(address: flow.custom))?.insecure ?? false)
    }

    var body: some View {
        StepPage(
            title: flow.signInRoot ? t("Sign in to your account") : t("Where are your vaults?"),
            subtitle: flow.signInRoot ? t("Start with the server your account is on. Your Emergency Kit names it.") : t("Pick the server that keeps your encrypted vaults. You can add accounts on other servers later.")
        ) {
            choice(cloud: true, title: t("Plaintext Cloud"), detail: t("We run the server, so there’s nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them."), icon: "cloud")
            choice(cloud: false, title: t("My own server"), detail: t("The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them."), icon: "server.rack")
            if !flow.useCloud {
                Field(label: t("Server address"), note: t("A domain, an IP address or a Tailscale name, with a port if it needs one.")) {
                    TextField("vault.example.com", text: $flow.custom)
                        .plainInput()
                        .urlKeyboard()
                        .onSubmit { next() }
                }
                if insecure { Note(text: t("Without https, anyone on your network can see which server you use.")) }
                if !recents.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Recent").font(.subheadline.weight(.medium)).foregroundStyle(Palette.muted)
                        ForEach(recents, id: \.self) { r in
                            Button { flow.custom = r } label: {
                                Label(r, systemImage: "clock.arrow.circlepath").font(.callout.monospaced())
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(Palette.accent)
                        }
                    }
                }
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
        } actions: {
            Button {
                next()
            } label: {
                Busy(busy) { Text("Continue") }.tint(Palette.accentFg)
            }
            .buttonStyle(PrimaryButtonStyle(busy: busy))
            .disabled(busy || !ready)
            if flow.signInRoot {
                Button("Create a new account instead") { next(mode: .create) }
                .font(.callout)
                .buttonStyle(.plain)
                .foregroundStyle(Palette.accent)
                .disabled(busy || !ready)
            }
            if busy && slow {
                Text(t("Still connecting to {server}…", ["server": checking])).font(.footnote).foregroundStyle(Palette.muted)
                Button("Stop waiting", action: cancel).buttonStyle(SecondaryButtonStyle())
            }
        }
        // A stalled server holds the check for over a minute: after a few seconds, say so.
        .task(id: busy) {
            slow = false
            guard busy else { return }
            try? await Task.sleep(for: .seconds(8))
            if !Task.isCancelled { slow = true }
        }
        .onDisappear { if busy { cancel() } }
    }

    private func choice(cloud: Bool, title: String, detail: String, icon: String) -> some View {
        Button {
            withAnimation(.easeOut(duration: 0.15)) { flow.useCloud = cloud }
        } label: {
            HStack(spacing: 14) {
                Image(systemName: icon).font(.title2).frame(width: 32).foregroundStyle(Palette.accent)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.headline).foregroundStyle(Palette.fg)
                    Text(detail).font(.subheadline).foregroundStyle(Palette.muted).fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                Image(systemName: flow.useCloud == cloud ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(flow.useCloud == cloud ? Palette.accent : Palette.line)
            }
            .padding(16)
            .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(flow.useCloud == cloud ? Palette.accent : Palette.line))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(flow.useCloud == cloud ? .isSelected : [])
    }

    /// Continue and Return sign in on the lock screen's sign-in; its secondary
    /// button creates.
    private func next(mode: Flow.Mode? = nil) {
        // Return in the field doesn't go through the disabled button.
        guard !busy else { return }
        flow.mode = mode ?? (flow.signInRoot ? .signIn : flow.mode)
        error = nil
        let typed = flow.useCloud ? cloudServer() : flow.custom
        let address: ServerAddress
        do { address = try serverAddress(address: typed) } catch { self.error = errorText(error); return }
        busy = true
        checking = address.url.components(separatedBy: "://").last ?? address.url
        flow.serverCheck += 1
        let attempt = flow.serverCheck
        Task {
            let result = await Task.detached { Result { try serverInfo(server: address.url) } }.value
            // Cancelled or left meanwhile: this answer is for nobody.
            guard flow.serverCheck == attempt else { return }
            busy = false
            do {
                let info = try result.get()
                flow.server = address.url
                flow.info = info
                recentsRaw = ([address.url] + recents.filter { $0 != address.url }).prefix(5).joined(separator: "\n")
                // Still on this step (the root, for the lock screen's sign-in).
                if flow.path.last == .server || (flow.signInRoot && flow.path.isEmpty) {
                    flow.path.append(flow.mode == .create ? .create : .username)
                }
            } catch {
                self.error = errorText(error)
            }
        }
    }

    /// Stop waiting on the server; the step is as before Continue.
    private func cancel() {
        flow.serverCheck += 1
        busy = false
    }
}

struct CreateStep: View {
    @EnvironmentObject var flow: Flow
    @EnvironmentObject var model: AppModel
    @State private var reveal = false
    @State private var busy = false
    @State private var error: String?
    @State private var scanning = false

    private var first: Bool { flow.info?.first ?? false }
    private var needsInvite: Bool { !(flow.info?.open ?? true) && !first }
    private var setup: Bool { flow.info?.setup ?? false }
    private var ready: Bool {
        validUsername(username: flow.username) && passwordStrength(password: flow.password).level >= 1 && (!needsInvite || setup || !flow.invite.isEmpty) && (!setup || !flow.invite.isEmpty)
    }

    var body: some View {
        StepPage(title: t("Create your account"), subtitle: t("on {server}", ["server": flow.server.components(separatedBy: "://").last ?? flow.server])) {
            Field(label: t("Username"), note: t("Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name.")) {
                TextField("alex", text: $flow.username).plainInput().textContentType(.username)
            }
            VStack(alignment: .leading, spacing: 8) {
                Field(label: t("Password")) {
                    HStack {
                        Group {
                            if reveal { RevealedPassword(title: t("A long, memorable password"), text: $flow.password) } else { SecureField("A long, memorable password", text: $flow.password) }
                        }
                        .plainInput()
                        // Not .newPassword: with the app's associated domain, iOS would offer a random "Strong
                        // Password" here, which nobody can type from memory to unlock. This opts out of AutoFill.
                        .textContentType(.oneTimeCode)
                        .font(reveal ? .body.monospaced() : .body)
                        Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                            .buttonStyle(.plain)
                            .foregroundStyle(Palette.muted)
                            .accessibilityLabel(reveal ? t("Hide password") : t("Show password"))
                        GenerateOne(scope: .account) {
                            flow.password = $0
                            reveal = true
                        }
                    }
                }
                StrengthMeter(password: flow.password)
                Text("Not sure? The wand next to the eye suggests one that’s easy to remember.").font(.footnote).foregroundStyle(Palette.muted)
            }
            if setup {
                Field(label: t("Setup code"), note: t("The code the person who runs this server set, so nobody else can claim it first.")) {
                    TextField("Setup code", text: $flow.invite).plainInput()
                }
            } else if needsInvite || (flow.hasInvite && !first) {
                Field(label: needsInvite ? t("Invite code") : t("Invite code (optional)"), note: t("From the person who invited you. It also confirms who they are.")) {
                    HStack {
                        TextField("Paste the invite code", text: $flow.invite).plainInput().font(.body.monospaced())
                        Button { scanning = true } label: { Image(systemName: "qrcode.viewfinder") }
                            .buttonStyle(.plain)
                            .foregroundStyle(Palette.accent)
                            .accessibilityLabel("Scan an invite")
                    }
                }
            } else if !first {
                Button { flow.hasInvite = true } label: { Label("I have an invite", systemImage: "envelope.open") }
                    .font(.subheadline.weight(.medium))
                    .buttonStyle(.plain)
                    .foregroundStyle(Palette.accent)
            }
            if first { Note(text: t("Nobody has an account on this server yet, so yours becomes its admin."), icon: "info.circle", color: Palette.muted) }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
        } actions: {
            Button(action: create) {
                Busy(busy, t("Creating your account")) { Text("Create account") }.tint(Palette.accentFg)
            }
            .buttonStyle(PrimaryButtonStyle(busy: busy))
            .disabled(!ready || busy)
        }
        .sheet(isPresented: $scanning) {
            CodeScanner(title: t("Scan an invite"), prompt: t("Scan the invite code the person who invited you shows, or paste their invite link.")) { code in
                guard let l = parseInviteLink(link: code) else { return t("That isn't a Plaintext invite.") }
                if let s = l.server, (try? serverAddress(address: s))?.url != flow.server {
                    return t("This invite is for {server}. Go back and choose that server.", ["server": s])
                }
                flow.invite = l.code
                return nil
            }
        }
    }

    private func create() {
        error = nil
        busy = true
        let (server, username, password) = (flow.server, flow.username.lowercased(), flow.password)
        // A fresh server has no inviters: drop a code typed for another server.
        let invite = first && !setup ? "" : flow.invite.trimmingCharacters(in: .whitespaces)
        let gen = model.lockGen
        // A lock since the owner's check (the lock screen's sheet) or since unlocking.
        guard model.mayAdd(since: gen) else {
            error = t("Plaintext locked. Unlock it first, then add the account.")
            busy = false
            return
        }
        Task {
            defer { busy = false }
            do {
                let r = try await model.call { try $0.signup(server: server, username: username, password: password, invite: invite.isEmpty ? nil : invite) }
                flow.signup = r
                model.remember(r.account, secretKey: r.secretKey, unlock: r.unlock)
                if model.addInterrupted(flow, since: gen) { return }
                // Best effort, with the password still at hand: signup has succeeded
                // either way, and the kit shows meanwhile.
                if r.unlock == nil {
                    flow.accountLogin = .failure(PlaintextError.SignedOut(message: ""))
                } else {
                    let kit = EmergencyKit.pdf(secretKey: r.secretKey, server: r.account.server, username: r.account.username)
                    flow.kitPDF = kit
                    let flow = flow
                    Task {
                        do {
                            flow.accountLogin = .success(try await model.call { try $0.saveAccountLogin(account: r.account.id, password: password, secretKey: r.secretKey, kit: kit) })
                        } catch PlaintextError.Locked {
                            // Locked mid-save: it may have been pushed, so say nothing rather than "couldn't".
                        } catch {
                            flow.accountLogin = .failure(error)
                            // Past the kit step already: its note isn't there to say so (and nothing over the lock screen).
                            if flow.path.last != .kit && !model.locked { model.banner = t("Plaintext couldn't save a login for this account in your Account vault. You can add it yourself.") }
                        }
                    }
                }
                flow.password = ""
                flow.path.append(.kit)
            } catch {
                self.error = errorText(error)
            }
        }
    }
}

struct KitStep: View {
    @EnvironmentObject var flow: Flow
    @EnvironmentObject var model: AppModel
    @State private var pdf: Data?
    @State private var saving = false
    @State private var largeKey = false
    @State private var saved = false

    var body: some View {
        let r = flow.signup
        StepPage(title: t("Save your Emergency Kit"), subtitle: t("Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe.")) {
            if let r {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Secret Key").font(.subheadline.weight(.medium)).foregroundStyle(Palette.muted)
                    CodeBlock(text: r.secretKey, size: .title2)
                        .accessibilityLabel(t("Secret Key {key}", ["key": r.secretKey.map { String($0) }.joined(separator: " ")]))
                    Button { largeKey = true } label: { Label("Large type", systemImage: "textformat.size") }
                        .font(.subheadline.weight(.medium))
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                }
                LabeledRow(label: t("Server"), value: r.account.server)
                LabeledRow(label: t("Username"), value: r.account.username)
                if let w = r.warning { Note(text: w, icon: "exclamationmark.triangle", color: Palette.warn) }
                switch flow.accountLogin {
                case .success(let attached):
                    Note(text: attached ? t("Your password and Secret Key are also in a login in your Account vault, with this kit attached. Keep the kit outside the vault too: a copy inside can’t open it.") : t("Your password and Secret Key are also in a login in your Account vault, but the kit couldn’t be attached to it. Keep the kit outside the vault too: a copy inside can’t open it."), icon: "info.circle", color: Palette.muted)
                case .failure:
                    Note(text: t("Plaintext couldn’t save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later."))
                case nil:
                    EmptyView()
                }
            }
        } actions: {
            if let pdf, let r {
                HStack(spacing: 12) {
                    Button { saving = true } label: { Label("Save as PDF", systemImage: "square.and.arrow.down") }
                        .buttonStyle(SecondaryButtonStyle())
                    Button { EmergencyKit.print(pdf); saved = true } label: { Label("Print", systemImage: "printer") }
                        .buttonStyle(SecondaryButtonStyle())
                }
                .kitExporter(isPresented: $saving, pdf: pdf, username: r.account.username) { saved = true }
            }
            // Also without the PDF (it didn't render): the kit can still be copied.
            if let r {
                Button { model.copy(EmergencyKit.text(secretKey: r.secretKey, server: r.account.server, username: r.account.username), what: t("Emergency Kit")); saved = true } label: { Label("Copy as text", systemImage: "doc.on.doc") }
                    .buttonStyle(SecondaryButtonStyle())
                Button("I’ve saved it") { flow.path.append(.biometrics) }
                    .buttonStyle(PrimaryButtonStyle())
                    .disabled(!saved)
                if !saved {
                    Text("Save, print or copy the kit first.").font(.footnote).foregroundStyle(Palette.muted).frame(maxWidth: .infinity)
                }
            }
        }
        .navigationBarBackButtonHiddenCompat()
        .sheet(isPresented: $largeKey) { LargeType(text: r?.secretKey ?? "") }
        .task {
            if let r { pdf = flow.kitPDF ?? EmergencyKit.pdf(secretKey: r.secretKey, server: r.account.server, username: r.account.username) }
        }
    }
}

struct LabeledRow: View {
    let label: String
    let value: String
    var mono = true
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.subheadline).foregroundStyle(Palette.muted)
            Text(value).font(mono ? .body.monospaced() : .body).foregroundStyle(Palette.fg)
        }
        .accessibilityElement(children: .combine)
    }
}

extension View {
    func navigationBarBackButtonHiddenCompat() -> some View { navigationBarBackButtonHidden(true) }
}

struct BiometricsStep: View {
    @EnvironmentObject var flow: Flow
    @EnvironmentObject var model: AppModel
    @AppStorage(Prefs.biometrics) private var biometrics = true

    var body: some View {
        let name = Biometrics.name ?? Biometrics.fallback
        StepPage(title: t("Unlock with {name}", ["name": name]), subtitle: t("Open Plaintext with {name} instead of typing your Plaintext password each time. This doesn't store your password; the keys stay in this device's keychain.", ["name": name])) {
            HStack {
                Spacer()
                Image(systemName: Biometrics.icon).font(.system(size: 72, weight: .light)).foregroundStyle(Palette.accent).padding(.vertical, 24)
                Spacer()
            }
            .accessibilityHidden(true)
        } actions: {
            if Biometrics.available {
                Button(["Face ID", "Touch ID", "Optic ID"].contains(name) ? t("Turn on {name}", ["name": name]) : t("Turn on unlocking with {name}", ["name": name])) { done(true) }.buttonStyle(PrimaryButtonStyle())
            }
            Button("Not now") { done(false) }.buttonStyle(SecondaryButtonStyle())
        }
        .navigationBarBackButtonHiddenCompat()
        // Already on for the other accounts: it covers this one too.
        .onAppear { if model.known.count > 1 && biometrics && Biometrics.available { done(true) } }
    }

    private func done(_ on: Bool) {
        // One setting for every account: "Not now" on an added account leaves the
        // others as they are (turning it off would end their stored sessions).
        let adding = model.known.count > 1
        let turnedOn = on && !biometrics
        if on || !adding { biometrics = on }
        if let r = flow.signup {
            model.added(r.account, unlock: r.unlock, secretKey: r.secretKey)
        } else if let l = flow.login {
            model.added(l.account, unlock: l.unlock, secretKey: flow.secretKey)
        }
        if adding && turnedOn { model.biometricsChanged() }
        flow.finish()
    }
}

struct UsernameStep: View {
    @EnvironmentObject var flow: Flow
    @State private var scanning = false

    var body: some View {
        StepPage(title: t("Sign in"), subtitle: t("Swap codes with a device that's already signed in, or scan the code on your Emergency Kit.\n\nNo other device with you? Type the Secret Key from your kit. With your password, that's all a new device needs.")) {
            Field(label: t("Username")) {
                TextField("alex", text: $flow.username).plainInput().textContentType(.username)
            }
        } actions: {
            Button { flow.path.append(.showCode) } label: { Label("Show a code to scan", systemImage: "qrcode") }
                .buttonStyle(PrimaryButtonStyle())
            Button { scanning = true } label: { Label("Scan your Emergency Kit or another device", systemImage: "qrcode.viewfinder") }
                .buttonStyle(SecondaryButtonStyle())
            Button("Enter Secret Key") { flow.path.append(.secretKey) }
                .buttonStyle(SecondaryButtonStyle())
                .disabled(!validUsername(username: flow.username.lowercased()))
        }
        .sheet(isPresented: $scanning) {
            CodeScanner(title: t("Scan a sign-in code"), prompt: t("Scan the code on your Emergency Kit, or on a signed-in device under Settings → Add a device.")) { code in
                if isPairingCode(code: code) { return t("That's the code a new device shows. Scan it from a device that's already signed in, under Settings → your account → Add a device.") }
                guard let d = parseDeviceCode(code: code) else { return t("That isn't a Plaintext sign-in code.") }
                (flow.server, flow.username, flow.secretKey) = (d.server, d.username, d.secretKey)
                scanning = false
                flow.path.append(.password)
                return nil
            }
        }
    }
}

/// The other way round: this device shows a code, and a signed-in phone scans it and sends the username and Secret Key,
/// sealed to this device (DESIGN "Signing in by showing a code"). Then only the password is left.
struct ShowCodeStep: View {
    @EnvironmentObject var flow: Flow
    @EnvironmentObject var model: AppModel
    @State private var code: String?
    @State private var error: String?
    /// Bumped by Refresh the code: a new code, and the old one's wait is ignored.
    @State private var attempt = 0

    var body: some View {
        StepPage(title: t("Scan this code with your phone"), subtitle: t("On a phone or tablet that’s signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you’ll type it next.")) {
            VStack(spacing: 16) {
                if let code {
                    QRImage(text: code).frame(maxWidth: 260)
                    HStack(spacing: 8) {
                        Waiting()
                        Text("Waiting for your phone…").foregroundStyle(Palette.muted)
                    }
                } else if error == nil {
                    CodeOnItsWay()
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .frame(maxWidth: .infinity)
        } actions: {
            if error != nil { Button("Refresh the code") { attempt += 1 }.buttonStyle(PrimaryButtonStyle()) }
        }
        .task(id: attempt) { await run() }
    }

    private func run() async {
        (code, error) = (nil, nil)
        let server = flow.server
        do {
            let p = try await model.call { try $0.startPairing(server: server) }
            guard !Task.isCancelled else { return }
            code = p.code()
            // Each wait gives up after about 20 seconds; leaving the step stops asking again.
            while !Task.isCancelled {
                guard let d = try await Task.detached(operation: { try p.wait() }).value else { continue }
                guard !Task.isCancelled else { return }
                (flow.username, flow.secretKey) = (d.username, d.secretKey)
                flow.path.removeLast()
                flow.path.append(.password)
                return
            }
        } catch {
            guard !Task.isCancelled else { return }
            code = nil
            self.error = errorText(error)
        }
    }
}

struct SecretKeyStep: View {
    @EnvironmentObject var flow: Flow
    @State private var error: String?

    var body: some View {
        StepPage(title: t("Enter your Secret Key"), subtitle: t("It's on your Emergency Kit and starts with A1. Dashes and capitals don't matter.")) {
            Field(label: t("Secret Key")) {
                TextField("A1-XXXXXXX-XXXXXXX-XXXXXXX-XXXXXXX", text: $flow.secretKey, axis: .vertical)
                    .plainInput()
                    .font(.body.monospaced())
                    .padding(.vertical, 12)
                    .onSubmit(next)
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
        } actions: {
            Button("Continue", action: next).buttonStyle(PrimaryButtonStyle()).disabled(flow.secretKey.count < 10)
        }
    }

    private func next() {
        do {
            flow.secretKey = try normalizeSecretKey(secretKey: flow.secretKey)
            error = nil
            flow.path.append(.password)
        } catch {
            self.error = errorText(error)
        }
    }
}

struct PasswordStep: View {
    @EnvironmentObject var flow: Flow
    @EnvironmentObject var model: AppModel
    @State private var busy = false
    /// What a sign-in waiting for the security key continues with.
    @State private var keySecret = ""
    /// That sign-in's approval page: the key step shows only while that one waits.
    @State private var keyOwn: String?
    @State private var keyGen = 0
    @State private var error: String?
    @FocusState private var focused: Bool

    var body: some View {
        StepPage(title: t("Enter your password"), subtitle: "\(flow.username)@\(flow.server.components(separatedBy: "://").last ?? flow.server)") {
            if model.keyPage != nil && model.keyPage == keyOwn && !keySecret.isEmpty {
                KeyStepView { l in signedIn(l, secretKey: keySecret, since: keyGen) }
            } else {
                Field(label: t("Password")) {
                    SecureField("Password", text: $flow.password).textContentType(.password).focused($focused).onSubmit(signIn)
                }
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
        } actions: {
            Button(action: signIn) {
                Busy(busy, t("Signing in")) { Text("Sign in") }.tint(Palette.accentFg)
            }
            .buttonStyle(PrimaryButtonStyle(busy: busy))
            .disabled(flow.password.isEmpty || busy)
        }
        .onAppear { focused = true }
    }

    private func signIn() {
        guard !flow.password.isEmpty, !busy else { return }
        error = nil
        busy = true
        let (server, sk, pw) = (flow.server, flow.secretKey, flow.password)
        let gen = model.lockGen
        // A lock since the owner's check (the lock screen's sheet) or since unlocking.
        guard model.mayAdd(since: gen) else {
            error = t("Plaintext locked. Unlock it first, then add the account.")
            busy = false
            return
        }
        Task {
            defer { busy = false }
            do {
                signedIn(try await model.login(server: server, secretKey: sk, password: pw), secretKey: sk, since: gen)
            } catch PlaintextError.KeyNeeded {
                (keySecret, keyGen, keyOwn) = (sk, gen, model.keyPage)
                flow.password = ""
            } catch {
                self.error = errorText(error)
            }
        }
    }

    private func signedIn(_ l: LoginResult, secretKey sk: String, since gen: Int) {
        flow.login = l
        model.remember(l.account, secretKey: sk, unlock: l.unlock)
        if model.addInterrupted(flow, since: gen) { return }
        flow.password = ""
        flow.path.append(.biometrics)
    }
}
