import SwiftUI

/// The account's security keys for signing in, on its Settings page (DESIGN "Signing in with a security key"): the
/// list, removing one with the password, and how many recovery codes are left. Adding one asks the key itself for
/// the server's host, which Apple's API allows an app only for its associated domains, never for every self-hosted
/// server, so keys are added from the CLI (`plaintext signin-key add`), the web app or the Android app.
struct SigninKeysSection: View {
    @EnvironmentObject var model: AppModel
    let known: KnownAccount
    @State private var keys: SigninKeysData?
    @State private var failed: String?
    @State private var removing: SigninKeyData?

    var body: some View {
        Section {
            if let k = keys {
                ForEach(k.keys, id: \.id) { s in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(s.name).foregroundStyle(Palette.fg)
                            Text("Added \(date(seconds: s.added))").font(.caption).foregroundStyle(Palette.muted)
                        }
                        Spacer()
                        Button("Remove", role: .destructive) { removing = s }.buttonStyle(.borderless)
                    }
                }
            } else if let failed {
                Text(failed).foregroundStyle(Palette.muted)
            } else {
                ProgressView()
            }
        } header: {
            Text("Security keys for signing in")
        } footer: {
            if let k = keys {
                Text((k.keys.isEmpty
                    ? "Signing in on a new device needs only your password and Secret Key. With a security key added, it needs the key too."
                    : "Signing in on a new device needs one of these keys, besides your password and Secret Key. \(k.codesLeft) recovery codes left.")
                    + " Add a key with `plaintext signin-key add` in the CLI, in the web app's Settings, or in the Android app."
                    + (k.keys.isEmpty ? "" : " Removing one works only where you signed in with the key itself or a recovery code, not with the approval page this app uses."))
            }
        }
        .task(id: known.id) { await load() }
        .sheet(item: $removing) { key in
            RemoveSigninKey(known: known, key: key, last: keys?.keys.count == 1) {
                removing = nil
                model.flash("Removed \(key.name)")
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
                    Text(last ? "It's the last one, so signing in won't need a key any more, and the recovery codes stop working." : "Signing in won't take this key any more.")
                    Text("Your server allows this only if this device signed in with the key itself or a recovery code. If it signed in through the approval page, remove the key from the CLI or the web app instead.").font(.caption).foregroundStyle(Palette.muted)
                    SecureField("Password", text: $password).textContentType(.password).onSubmit(remove)
                } footer: {
                    if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Remove \(key.name)?")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .destructiveAction) {
                    Button(role: .destructive, action: remove) { if busy { ProgressView().controlSize(.small) } else { Text("Remove") } }
                        .disabled(busy || password.isEmpty)
                }
            }
        }
        #if os(macOS)
        .frame(width: 420, height: 260)
        #endif
        .interactiveDismissDisabled(busy)
    }

    private func remove() {
        guard !busy, !password.isEmpty else { return }
        guard let sk = Keychain.secretKey(for: known) else {
            error = "This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."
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
