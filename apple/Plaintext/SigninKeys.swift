import SwiftUI

/// The account's security keys for signing in, on its Settings page (DESIGN "Signing in with a security key"): the
/// list, adding and removing one with the password, and how many recovery codes are left. Adding one asks the key
/// itself for the server's host: through Apple's API on Plaintext Cloud (`SecurityKey`), else over NFC on an iPhone
/// (`NfcKey`) or USB on a Mac (the ffi's `usb_key_*`); an iPad adds one for another server from the CLI, the web app or
/// the other apps.
struct SigninKeysSection: View {
    @EnvironmentObject var model: AppModel
    let known: KnownAccount
    @State private var keys: SigninKeysData?
    @State private var failed: String?
    @State private var removing: SigninKeyData?
    @State private var adding = false

    var body: some View {
        Section {
            if let k = keys {
                ForEach(k.keys, id: \.id) { s in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(s.name).foregroundStyle(Palette.fg)
                            Text(t("Added {date}", ["date": date(seconds: s.added)])).font(.caption).foregroundStyle(Palette.muted)
                        }
                        Spacer()
                        if k.letIn { Button("Remove", role: .destructive) { removing = s }.buttonStyle(.borderless) }
                    }
                }
                if k.letIn && AddSigninKey.route(known, first: k.keys.isEmpty) != nil {
                    Button { adding = true } label: { Label("Add a security key", systemImage: "key") }
                }
            } else if let failed {
                Text(failed).foregroundStyle(Palette.muted)
            } else {
                Loading(rows: 1)
            }
        } header: {
            Text("Security keys for signing in")
        } footer: {
            if let k = keys {
                Text((k.keys.isEmpty
                    ? t("Signing in on a new device needs only your password and Secret Key. With a security key added, it needs the key too.")
                    : t("Signing in on a new device needs one of these keys, besides your password and Secret Key. {n} recovery codes left.", n: Int(k.codesLeft)))
                    + (!k.letIn
                        ? " " + t("This device's sign-in can't change your keys (it was approved on the server's page, or started before the account had keys): sign in here again with a recovery code, or change them from a device that can.")
                        : AddSigninKey.route(known, first: k.keys.isEmpty) != nil ? ""
                        : " " + t("Add a key with `plaintext signin-key add` in the CLI, in the web app at your server's own address, or in the Android, Windows or Linux app.")))
            }
        }
        .task(id: known.id) { await load() }
        .sheet(isPresented: $adding) {
            AddSigninKey(known: known, have: keys?.keys ?? []) {
                model.flash(t("Security key added"))
                Task { await load() }
            }
            .environmentObject(model)
        }
        .sheet(item: $removing) { key in
            RemoveSigninKey(known: known, key: key, last: keys?.keys.count == 1) {
                removing = nil
                model.flash(t("Removed {name}", ["name": key.name]))
                Task { await load() }
            }
            .environmentObject(model)
        }
    }

    private func load() async {
        let id = known.id
        do {
            keys = try await model.call { try $0.signinKeys(account: id) }
            failed = nil
        } catch { failed = errorText(error) }
    }
}

extension SigninKeyData: Identifiable {}

/// Removing a key is signed with the password, as every change to the keys is.
private struct RemoveSigninKey: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    let key: SigninKeyData
    let last: Bool
    let onRemoved: () -> Void
    @State private var password = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(last ? t("It’s the last one, so signing in won’t need a key any more, and the recovery codes stop working.") : t("Signing in won't take this key any more."))
                    SecureField("Password", text: $password).textContentType(.password).onSubmit(remove)
                } footer: {
                    if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                }
            }
            .formStyle(.grouped)
            .navigationTitle(t("Remove {name}?", ["name": key.name]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .destructiveAction) {
                    Button(role: .destructive, action: remove) { Busy(busy, t("Removing"), small: true) { Text("Remove") } }
                        .disabled(busy || password.isEmpty)
                }
            }
        }
        #if os(macOS)
        .frame(width: 420, height: 260)
        #endif
        .staysOpen(busy)
    }

    private func remove() {
        guard !busy, !password.isEmpty else { return }
        guard let sk = Keychain.secretKey(for: known) else {
            error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")
            return
        }
        let (id, account, pw) = (key.id, known.id, password)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { try $0.removeSigninKey(account: account, secretKey: sk, password: pw, id: id) }
                onRemoved()
            } catch { self.error = errorText(error) }
        }
    }
}

/// Adding a key, as the Android app does: a name and the password, then the key makes a credential for the
/// server's RP ID and proves it (two touches). The first key's recovery codes show once.
private struct AddSigninKey: View {
    /// How this device asks the key: Apple's API on Plaintext Cloud (any key, any port the device has, and the key's
    /// PIN in the system's prompt), else NFC on an iPhone or USB on a Mac (the PIN typed here). None on an iPad for another
    /// server (DESIGN "What Apple allows").
    enum Route { case apple, nfc, usb }

    static func route(_ known: KnownAccount, first: Bool) -> Route? {
        // Before iOS 17.4 and macOS 14.4 Apple's API can't skip the keys already added, so the same key could be added
        // twice: only the first key there.
        if SecurityKey.covers(known), first || SecurityKey.skipsAdded { return .apple }
        #if os(iOS)
        if NfcKey.available { return .nfc }
        return nil
        #else
        return .usb
        #endif
    }

    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let known: KnownAccount
    let have: [SigninKeyData]
    let onAdded: () -> Void
    @State private var name = ""
    @State private var password = ""
    @State private var pin = ""
    @State private var step: String?
    @State private var error: String?
    @State private var codes: [String]?

    var body: some View {
        NavigationStack {
            Form {
                if let codes {
                    Section {
                        Text(codes.joined(separator: "\n")).font(.body.monospaced()).textSelection(.enabled)
                        Button("Copy") {
                            // Kept through a lock: going to Notes to paste them may lock the app, and these show only once.
                            Clipboard.copy(codes.joined(separator: "\n"), seconds: Prefs.clipboard, lockClears: false)
                            model.flash(t("Recovery codes copied"))
                        }
                    } footer: {
                        Text("Each one signs in once in place of your key. Write them down now and keep them apart from your keys: they won't be shown again.")
                    }
                } else {
                    Section {
                        TextField("Name", text: $name).plainInput()
                        SecureField("Password", text: $password).textContentType(.oneTimeCode).onSubmit(add)
                        if Self.route(known, first: have.isEmpty) != .apple { SecureField("Key PIN", text: $pin).textContentType(.oneTimeCode).onSubmit(add) }
                    } footer: {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Your current Plaintext password, the one you unlock with. It signs this change, so nobody holding your unlocked device can add a key of their own.")
                            if Self.route(known, first: have.isEmpty) != .apple {
                                Text("The key PIN is the key's own FIDO2 PIN, not your password: the key asks for it before it makes a login. Leave it empty if your key has none.")
                            }
                            Text(have.isEmpty
                                ? t("Once it's added, signing in on a new device needs this key too, besides your password and Secret Key. You'll get recovery codes for when you don't have it.")
                                : t("Any one of your keys will sign in, so a spare kept somewhere safe covers a lost one. Your recovery codes stay the same."))
                            if let step { Label(step, systemImage: "key").foregroundStyle(Palette.fg) }
                            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle(codes == nil ? t("Add a security key") : t("Recovery codes"))
            .inlineTitle()
            .toolbar {
                if codes != nil {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                } else {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(step != nil) }
                    ToolbarItem(placement: .confirmationAction) {
                        Button(action: add) { Busy(step != nil, small: true) { Text("Continue") } }
                            .disabled(step != nil || password.isEmpty || name.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
        }
        #if os(macOS)
        .frame(width: 440, height: 360)
        #endif
        .staysOpen(step != nil || codes != nil)
        .onAppear { if name.isEmpty { name = have.isEmpty ? "YubiKey" : "YubiKey \(have.count + 1)" } }
    }

    private func add() {
        guard step == nil, !password.isEmpty else { return }
        // What the server would refuse anyway, before the two touches.
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty || trimmed.utf8.count > 64 { return error = t("Name the key in 1 to 64 characters.") }
        if have.contains(where: { $0.name == trimmed }) { return error = t("You already have a security key with that name.") }
        if have.count >= 10 { return error = t("An account can have at most 10 security keys.") }
        guard let sk = Keychain.secretKey(for: known) else {
            error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")
            return
        }
        let (account, pw, keyName, keyPin) = (known.id, password, trimmed, pin)
        let route = Self.route(known, first: have.isEmpty)
        error = nil
        step = route == .nfc ? t("Hold your key to the top of your iPhone (1 of 2).")
            : route == .usb ? t("Plug in your key, then touch it when it blinks (1 of 2).")
            : t("Use your key when asked (1 of 2).")
        Task {
            defer { step = nil }
            do {
                // Left for another app during the prompts: lock now, once the app had a moment to come back to the front.
                defer { Task { try? await Task.sleep(for: .seconds(1)); model.lockIfLeft() } }
                let req = try await model.call { try $0.signinKeyRequest(account: account) }
                let exclude = have.filter { $0.rpId == req.rpId }.map(\.id)
                let proof: SigninKeyProof
                let answer: SigninKeyAnswer
                #if os(iOS)
                if route == .nfc {
                    let reg = try await NfcKey.register(req, exclude: exclude, pin: keyPin)
                    proof = try await model.call { try $0.signinKeyProof(account: account, registration: reg) }
                    step = t("Hold your key to your iPhone once more (2 of 2).")
                    answer = try await NfcKey.prove(rpId: req.rpId, proof: proof, pin: keyPin)
                } else {
                    (proof, answer) = try await viaApple(account: account, req: req, exclude: exclude)
                }
                #else
                if route == .usb {
                    let reg = try await Task.detached { try usbKeyRegister(request: req, exclude: exclude, pin: keyPin) }.value
                    proof = try await model.call { try $0.signinKeyProof(account: account, registration: reg) }
                    step = t("Touch your key once more (2 of 2).")
                    answer = try await Task.detached { [proof] in try usbKeyProve(rpId: req.rpId, proof: proof, pin: keyPin) }.value
                } else {
                    (proof, answer) = try await viaApple(account: account, req: req, exclude: exclude)
                }
                #endif
                step = t("Saving…")
                let new = try await model.call { try $0.addSigninKey(account: account, secretKey: sk, password: pw, name: keyName, proof: proof, answer: answer) }
                onAdded()
                if new.isEmpty { dismiss() } else { codes = new }
            } catch {
                #if os(iOS)
                self.error = NfcKey.text(error) ?? SecurityKey.text(error)
                #else
                self.error = SecurityKey.text(error)
                #endif
            }
        }
    }

    /// Apple's API makes the credential and proves it, signing a clientDataJSON of its own, which goes in the proof.
    private func viaApple(account: String, req: SigninKeyRequest, exclude: [Data]) async throws -> (SigninKeyProof, SigninKeyAnswer) {
        let att = try await model.throughPrompt(lockAfter: false) { try await SecurityKey.register(rpId: req.rpId, userId: req.userId, userName: req.userName, exclude: exclude) }
        var proof = try await model.call { try $0.signinKeyProof(account: account, registration: attestationAuthData(attestationObject: att)) }
        step = t("Use your key once more (2 of 2).")
        let challenge = try SecurityKey.challenge(in: proof.clientData)
        let a = try await model.throughPrompt(lockAfter: false) { try await SecurityKey.assert(rpId: req.rpId, challenge: challenge, allowed: [proof.credentialId]) }
        proof.clientData = a.clientData
        return (proof, SigninKeyAnswer(authData: a.authData, signature: a.signature))
    }
}
