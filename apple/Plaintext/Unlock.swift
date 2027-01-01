import SwiftUI

/// Biometrics right away; a password below as the fallback.
struct UnlockView: View {
    @EnvironmentObject var model: AppModel
    @State private var password = ""
    @State private var accountId = ""
    @State private var busy = false
    @State private var error: String?
    @State private var signingIn = false
    @State private var keyLost = false
    @State private var confirmRemove = false
    /// The account a sign-in is waiting on its security key for.
    @State private var keyFor: KnownAccount?
    /// The approval page of the sign-in `keyFor` started: the key step shows only while that one waits.
    @State private var keyOwn: String?
    @State private var keyGen = 0
    /// This lock screen asked for Touch ID by itself already.
    @State private var asked = false
    @FocusState private var focused: Bool

    private var target: KnownAccount? { model.known(accountId) ?? model.lockedAccounts.first }
    private var canBiometric: Bool { model.known.contains(where: Keychain.hasSession) }

    var body: some View {
        Group {
            #if os(macOS)
            desktop
            #else
            phone
            #endif
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg.ignoresSafeArea())
        .task {
            accountId = model.lockedAccounts.first?.id ?? ""
            #if DEBUG && os(macOS)
            // The Mac screenshots (ShotDriver) photograph this screen before asking.
            if ProcessInfo.processInfo.environment["PT_SHOTS"] != nil { asked = true; return }
            #endif
            if canBiometric { await ask() } else { focused = true }
        }
        #if os(macOS)
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in Task { await ask() } }
        #endif
        .onChanged(of: model.addAborted) { _, _ in signingIn = false }
        .onChanged(of: accountId) { _, _ in keyLost = false; error = nil }
        .sheet(isPresented: $signingIn, onDismiss: model.endOwnerCheck) {
            Onboarding(adding: true, signIn: true) { signingIn = false }
                #if os(macOS)
                .frame(width: 520, height: 640)
                #endif
        }
    }

    /// Biometrics by themselves. On a Mac only once Plaintext is in front (it also locks behind other apps, and the prompt
    /// would come up over them) with no question of its own on screen (a browser's to pair), and once: the app is in front
    /// again as a cancelled prompt closes (#1971).
    private func ask() async {
        #if os(macOS)
        guard !asked, canBiometric, NSApp.isActive, PromptWindow.open == 0 else { return }
        asked = true
        #endif
        await model.unlockWithBiometrics()
    }

    #if os(macOS)
    /// One calm column a little above the middle: the wordmark and whose vaults these are, Touch ID as a round target,
    /// "or", the password; the Emergency Kit small at the bottom (UI.md "Unlock" → "The look"). Smaller in a short window.
    private var desktop: some View {
        GeometryReader { g in
            let short = g.size.height < 720
            VStack(spacing: 0) {
                Spacer(minLength: 16)
                VStack(spacing: short ? 12 : 18) {
                    Wordmark(size: short ? 40 : 56)
                    Text(who)
                        .font(short ? .body : .title3)
                        .foregroundStyle(Palette.muted)
                        .multilineTextAlignment(.center)
                    if canBiometric {
                        RoundTarget(short: short)
                        HStack(spacing: 12) {
                            Rectangle().fill(Palette.line).frame(height: 1)
                            Text("or").foregroundStyle(Palette.muted)
                            Rectangle().fill(Palette.line).frame(height: 1)
                        }
                        .padding(.vertical, short ? 0 : 4)
                    }
                    form
                }
                .frame(width: 360)
                Spacer(minLength: 16)
                // A little above the window's middle.
                Color.clear.frame(height: g.size.height * 0.12)
                kit
                FeedbackLink().padding(.top, 6)
            }
            .padding(short ? 16 : 24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// Whose vaults these are: one account by name and server, several by name (and server when two share a name).
    private var who: String {
        let unique = Set(model.known.map(\.username)).count == model.known.count
        let names = model.known.map { unique ? $0.username : $0.name }
        guard let last = names.last else { return "" }
        if names.count == 1, let k = model.known.first { return t("{name} on {host}", ["name": k.username, "host": k.host]) }
        return t("{names} and {name}", ["names": names.dropLast().joined(separator: ", "), "name": last])
    }
    #endif

    private var phone: some View {
        VStack(spacing: 24) {
            Spacer()
            Wordmark(size: 36)
            // Which account this opens; with several, the picker below names each.
            if model.known.count == 1, let k = target {
                Text(t("{name} on {host}", ["name": k.username, "host": k.host]))
                    .font(.headline)
                    .foregroundStyle(Palette.muted)
                    .multilineTextAlignment(.center)
            }
            if canBiometric {
                Button {
                    Task { await model.unlockWithBiometrics() }
                } label: {
                    VStack(spacing: 10) {
                        // Past the prompt, opening the accounts takes a moment (a slow server, without this device's copies).
                        if model.unlocking { ProgressView().frame(height: 62) } else { Image(systemName: Biometrics.icon).font(.system(size: 52, weight: .light)) }
                        Text(t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])).font(.headline)
                    }
                    .foregroundStyle(Palette.accent)
                    .frame(minWidth: 200, minHeight: 120)
                }
                .buttonStyle(.plain)
                .disabled(model.unlocking)
            }
            form.frame(maxWidth: 360)
            Spacer()
            kit
            FeedbackLink()
        }
        .padding(24)
    }

    /// The account picker (several accounts), the password or the security key's step, and its error.
    private var form: some View {
        VStack(alignment: .leading, spacing: 10) {
            if model.known.count > 1 {
                Picker("Account", selection: $accountId) {
                    ForEach(model.lockedAccounts) { k in Text(k.name).tag(k.id) }
                }
                .pickerStyle(.menu)
                .labelsHidden()
            }
            if let k = keyFor, model.keyPage != nil, model.keyPage == keyOwn {
                KeyStepView { r in model.unlocked(k, r, since: keyGen) }
            } else {
            HStack {
                SecureField(model.known.count > 1 ? t("Password for {name}", ["name": target?.username ?? ""]) : t("Password"), text: $password)
                    .textContentType(.password)
                    .focused($focused)
                    .onSubmit(unlock)
                Button(action: unlock) {
                    Busy(busy) { Image(systemName: "arrow.right.circle.fill").font(.title2) }
                }
                .buttonStyle(.plain)
                .foregroundStyle(Palette.accent)
                .disabled(password.isEmpty || busy)
                .accessibilityLabel("Unlock")
            }
            .textFieldStyle(.plain)
            .padding(.horizontal, 12)
            .frame(minHeight: 48)
            .background(Palette.surface, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Palette.line))
            }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            // No passcode, so no lock-screen sign-in: an account this device can't
            // open any more (its Secret Key is gone) can at least be removed.
            if keyLost, let k = target {
                Button(t("Remove {name} from this device", ["name": k.name]), role: .destructive) { confirmRemove = true }
                    .font(.footnote)
                    .buttonStyle(.plain)
                    .confirmationDialog(t("Remove {name} from this device?", ["name": k.name]), isPresented: $confirmRemove, titleVisibility: .visible) {
                        Button("Remove", role: .destructive) {
                            error = nil
                            keyLost = false
                            model.removeFromDevice(k.id)
                            accountId = model.lockedAccounts.first?.id ?? ""
                        }
                    } message: {
                        Text("To use it here again, sign in with your Emergency Kit. Changes that didn't sync yet are kept for that.")
                    }
            }
        }
    }

    /// Needs the device owner's check, so not on a device without a passcode: signing out of every account there brings
    /// back first run.
    @ViewBuilder
    private var kit: some View {
        if Biometrics.available {
            Button("Sign in with your Emergency Kit") {
                Task {
                    if await model.confirmOwnerToAdd() {
                        model.cancelKeyStep()
                        keyFor = nil
                        signingIn = true
                    }
                }
            }
            .font(.footnote)
            .foregroundStyle(Palette.muted)
            .buttonStyle(.plain)
        }
    }

    private func unlock() {
        guard let k = target, !password.isEmpty, !busy else { return }
        busy = true
        error = nil
        let pw = password
        Task {
            defer { busy = false }
            do {
                try await model.unlock(k, password: pw)
                password = ""
            } catch PlaintextError.KeyNeeded {
                keyFor = k
                keyOwn = model.keyPage
                keyGen = model.lockGen
                password = ""
            } catch {
                self.error = errorText(error)
                if case PlaintextError.BadSecretKey = error, !Biometrics.available { keyLost = true }
            }
        }
    }
}

#if os(macOS)
/// Touch ID as a round target in the accent color with a soft glow, no box around it; it pulses while macOS asks and the vaults open
/// (30 seconds at most, so a prompt nobody answers doesn't keep drawing), and the line under it keeps two lines' height so nothing moves as it changes.
private struct RoundTarget: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var rested = false
    let short: Bool

    var body: some View {
        let size: CGFloat = short ? 64 : 84
        // Read here, not in the timeline: each read asks coreauthd (#1928).
        let icon = Biometrics.icon
        let title = t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])
        let pulsing = model.unlocking && !still && !rested
        VStack(spacing: short ? 8 : 12) {
            Button {
                Task { await model.unlockWithBiometrics() }
            } label: {
                TimelineView(.animation(minimumInterval: 1 / 30, paused: !pulsing)) { c in
                    let pulse = pulsing ? 1 + 0.05 * sin(c.date.timeIntervalSinceReferenceDate * 3) : 1
                    Image(systemName: icon)
                        .font(.system(size: size * 0.46, weight: .regular))
                        .foregroundStyle(Palette.accentFg)
                        .frame(width: size, height: size)
                        .background(Circle().fill(Palette.accent))
                        .shadow(color: Palette.accent.opacity(0.45), radius: short ? 12 : 18)
                        .scaleEffect(pulse)
                        .animation(.easeOut(duration: 0.4), value: rested)
                }
                .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .disabled(model.unlocking)
            .accessibilityLabel(title)
            .accessibilityValue(model.unlocking ? t("Unlocking") : "")
            // The dots while macOS asks and then the vaults open.
            HStack(spacing: 5) {
                Text(title)
                if model.unlocking { Dots() }
            }
            .font(.subheadline)
            .foregroundStyle(Palette.muted)
            .frame(height: 36, alignment: .top)
            .accessibilityHidden(true)
        }
        .task(id: model.unlocking) {
            rested = false
            guard model.unlocking, (try? await Task.sleep(for: .seconds(30))) != nil else { return }
            rested = true
        }
    }
}
#endif

/// A sign-in waiting for the account's security key (DESIGN "Signing in with a security key"), as the other apps do:
/// the device asks the key itself right away, through Apple's API on Plaintext Cloud, else over NFC on an iPhone or USB
/// on a Mac (`KeyRoute`). Or the server's page in the browser asks it, then Continue finishes here, unless the
/// account refuses the page. Or a recovery code.
struct KeyStepView: View {
    @EnvironmentObject var model: AppModel
    let done: (LoginResult) -> Void
    @State private var code = ""
    @State private var pin = ""
    @State private var wantsPin = false
    @State private var busy = false
    @State private var asking = false
    #if os(macOS)
    /// A USB ask can't be cancelled: one from a cancelled sign-in holds the key until it's touched or times out.
    @MainActor private static var usbAsking = false
    #endif
    @State private var error: String?
    @State private var request: PendingKeyRequest?
    @State private var route: KeyRoute?
    @State private var direct = false
    @State private var asked = false
    @Environment(\.openURL) private var openURL

    /// How this device asks the key: Apple's API (any key, any port, the PIN in the system's prompt), else NFC on an
    /// iPhone or USB on a Mac (the PIN typed here). None on an iPad for another server (DESIGN "What Apple allows").
    enum KeyRoute { case apple, nfc, usb }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("This account needs your security key to sign in on this device.").font(.headline)
            if let route {
                if wantsPin {
                    SecureField("Key PIN", text: $pin).textContentType(.oneTimeCode).onSubmit(ask)
                    Text("The key's own FIDO2 PIN, not your password.").font(.footnote).foregroundStyle(Palette.muted)
                }
                Button(action: ask) {
                    Busy(asking, t("Waiting for your key"), small: true) { Label("Use my security key", systemImage: "key") }
                }
                .buttonStyle(.borderedProminent)
                .labelStyle(.titleAndIcon) // In Settings it's in a list row: as on "Add people" (People.swift).
                .disabled(asking || busy)
                Text(route == .nfc ? t("Hold your key to the top of your iPhone when asked.")
                    : route == .usb ? t("Plug in your key, then touch it when it blinks.")
                    : t("Plug in your key or hold it to the device when asked, then touch it."))
                    .font(.footnote)
                    .foregroundStyle(Palette.muted)
            }
            if direct {
                Text(route == nil
                    ? t("This account refuses sign-ins approved on your server's page, and this device can't ask your key itself here, so only one of your recovery codes signs in on it.")
                    : t("This account refuses sign-ins approved on your server's page, so only your key or one of your recovery codes signs in here."))
                    .font(.footnote)
                    .foregroundStyle(Palette.muted)
            } else {
                Button {
                    if let p = model.keyPage, let u = URL(string: p) {
                        model.external = true
                        openURL(u)
                    }
                } label: {
                    Label(route == nil ? t("Approve with my security key") : t("Approve on my server’s page instead"), systemImage: route == nil ? "key" : "safari")
                }
                .disabled(asking && route != .usb) // a USB ask can't be cancelled: the page stays open meanwhile
                Text("That opens a page on your server in the browser, which asks your key: hold it to the device or plug it in. Then come back here and continue. Only approve a sign-in you just started yourself. Because that page could be sent to you by someone else, this device will ask for the key again at its next sign-in.")
                    .font(.footnote)
                    .foregroundStyle(Palette.muted)
            }
            TextField(direct ? t("Recovery code") : t("Or a recovery code"), text: $code)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .font(.body.monospaced())
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            HStack {
                Button("Cancel") { model.cancelKeyStep() }.disabled(busy)
                Spacer()
                Button(action: finish) {
                    Busy(busy) { Text("Continue") }
                }
                .buttonStyle(.borderedProminent)
                .disabled(busy || (asking && route != .usb) || (direct && code.trimmingCharacters(in: .whitespaces).isEmpty))
            }
        }
        .task {
            guard !asked else { return }
            asked = true
            direct = model.core.pendingDirectOnly()
            do {
                let r = try model.core.pendingKeyRequest()
                request = r
                if SecurityKey.covers(r) {
                    route = .apple
                } else {
                    #if os(iOS)
                    if NfcKey.available { route = .nfc }
                    #else
                    route = .usb
                    #endif
                }
            } catch {
                // None of the account's keys was added for this address: the key can't answer here, so it isn't asked.
                self.error = errorText(error)
            }
            // Over USB only with a key already plugged in, rather than saying at once that none is.
            #if os(macOS)
            if route == .usb && (!usbKeyPresent() || Self.usbAsking) { return }
            #endif
            if route != nil { ask() }
        }
    }

    /// Asks the key, then finishes the sign-in with its answer.
    private func ask() {
        guard let r = request, let route, !asking, !busy else { return }
        #if os(macOS)
        if route == .usb && Self.usbAsking {
            error = t("Your security key is still busy with an earlier sign-in. Touch it or wait a moment, then try again.")
            return
        }
        #endif
        asking = true
        #if os(macOS)
        if route == .usb { Self.usbAsking = true } // before the Task, so no other sign-in's auto-ask slips in
        #endif
        error = nil
        let keyPin = wantsPin && !pin.isEmpty ? pin : nil
        Task {
            defer { asking = false }
            var finishing = false
            // Left for another app during Apple's prompt: lock now, once the app had a moment to come back to the front
            // (not if the person went to the approval page meanwhile).
            defer { if route == .apple { Task { try? await Task.sleep(for: .seconds(1)); if !model.external { model.lockIfLeft() } } } }
            do {
                let id, authData, signature: Data
                var clientData: Data?
                #if os(iOS)
                if route == .nfc {
                    (id, authData, signature) = try await NfcKey.signIn(r, pin: keyPin)
                } else {
                    (id, authData, signature, clientData) = try await viaApple(r)
                }
                #else
                if route == .usb {
                    defer { Self.usbAsking = false }
                    let a = try await Task.detached { try usbKeySignIn(request: r, pin: keyPin) }.value
                    (id, authData, signature) = (a.credentialId, a.authData, a.signature)
                } else {
                    (id, authData, signature, clientData) = try await viaApple(r)
                }
                #endif
                // Cancelled, locked or finished with a code or the page meanwhile (Continue stays open while a USB
                // key is asked): this sign-in is gone or busy, and a later one asked for another answer.
                guard !busy, (try? model.core.pendingKeyRequest())?.clientData == r.clientData else { return }
                busy = true
                defer { busy = false }
                finishing = true
                let page = model.keyPage
                let result = try await model.call { try $0.finishLoginWithKey(credentialId: id, authData: authData, signature: signature, clientData: clientData) }
                done(result)
                if model.keyPage == page { model.keyPage = nil }
            } catch {
                // The key's own error, for a sign-in that's gone or finishing another way: nobody's waiting for it.
                // (The server's refusal of the answer always shows, though it can end the pending sign-in.)
                if !finishing { guard !busy, (try? model.core.pendingKeyRequest())?.clientData == r.clientData else { return } }
                #if os(iOS)
                if NfcKey.cancelled(error) || SecurityKey.cancelled(error) { return }
                if NfcKey.wantsPin(error) {
                    wantsPin = true
                    self.error = t("This key wants its PIN. Type it, then tap Use my security key.")
                    return
                }
                self.error = NfcKey.text(error) ?? SecurityKey.text(error)
                #else
                if SecurityKey.cancelled(error) { return }
                if case PlaintextError.Invalid(let m) = error, usbKeyWantsPin(message: m) { wantsPin = true }
                self.error = SecurityKey.text(error)
                #endif
            }
        }
    }

    /// Apple's API signs a clientDataJSON of its own, which the server gets as it is.
    private func viaApple(_ r: PendingKeyRequest) async throws -> (Data, Data, Data, Data?) {
        let challenge = try SecurityKey.challenge(in: r.clientData)
        let a = try await model.throughPrompt { try await SecurityKey.assert(rpId: r.rpId, challenge: challenge, allowed: r.credentialIds) }
        return (a.credentialId, a.authData, a.signature, a.clientData)
    }

    private func finish() {
        busy = true
        error = nil
        let c = code.trimmingCharacters(in: .whitespaces)
        let page = model.keyPage
        Task {
            defer { busy = false }
            do {
                let r = try await model.call { try $0.finishLogin(recovery: c.isEmpty ? nil : c) }
                done(r)
                if model.keyPage == page { model.keyPage = nil }
            } catch {
                self.error = errorText(error)
            }
        }
    }
}
