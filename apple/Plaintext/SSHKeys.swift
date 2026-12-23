import SwiftUI

/// *Generate key* and *Import key* under a private key's field in the editor (DESIGN "SSH keys"); `put` takes the field's
/// key from when they were pressed and the new one, as `sshFill` does.
struct SSHKeyTools: View {
    /// The field's private key.
    let now: String
    /// A key is being made: Save waits for it.
    @Binding var making: Bool
    let put: (String, String) -> Void
    @State private var importing = false

    var body: some View {
        HStack(spacing: 16) {
            Menu {
                Button("Ed25519 (recommended)") { make(.ed25519) }
                Button { make(.rsa3072) } label: { Text(verbatim: "RSA 3072") }
                Button { make(.rsa4096) } label: { Text(verbatim: "RSA 4096") }
            } label: { Busy(making, t("Generating")) { Text("Generate key") } }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .disabled(making)
            Button("Import key") { importing = true }
                .buttonStyle(.borderless)
                .sheet(isPresented: $importing) { ImportKeySheet(now: now) { put(now, $0) }.holdsLinks() }
        }
        .font(.subheadline)
        .tint(Palette.accent)
        .frame(minHeight: 32)
    }

    /// RSA takes a second or more: off the main thread, so the editor stays usable.
    private func make(_ kind: SshKeyKind) {
        making = true
        let was = now
        Task {
            let key = await Task.detached { sshGenerate(kind: kind) }.value
            making = false
            put(was, key)
        }
    }
}

/// *Import key*: a private key pasted or from its file, and its passphrase once it turns out to have one.
struct ImportKeySheet: View {
    /// The field's key: behind a passphrase, that's the one to open.
    let now: String
    let put: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var pasted = ""
    /// The chosen file's text, instead of what's pasted.
    @State private var file: String?
    @State private var locked = false
    @State private var passphrase = ""
    @State private var picking = false
    @State private var reading = false
    @State private var error: String?
    @FocusState private var onPassphrase: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Private key", text: $pasted, prompt: Text(verbatim: "-----BEGIN OPENSSH PRIVATE KEY-----"), axis: .vertical)
                        .labelsHidden()
                        .accessibilityLabel("Private key")
                        .lineLimit(5...10)
                        .plainInput()
                        .font(.footnote.monospaced())
                        .onChanged(of: pasted) { _, p in if !p.isEmpty { (file, locked, passphrase) = (nil, false, "") } }
                    Button { picking = true } label: { Label("Choose file…", systemImage: "doc") }
                } footer: { Text("Paste the private key, or choose its file.") }
                if locked {
                    Section {
                        SecureField("Passphrase", text: $passphrase)
                            .textContentType(.oneTimeCode) // out of AutoFill, as the editor's fields
                            .focused($onPassphrase)
                            .onSubmit(read)
                    } footer: { Text("This key has a passphrase. Plaintext uses it once, to open the key, and doesn't keep it.") }
                }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .background(Palette.bg)
            .navigationTitle(Text("Import key"))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(action: read) { Busy(reading, t("Importing"), small: true) { Text("Import") } }
                        .disabled(reading || (file ?? pasted).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .fileImporter(isPresented: $picking, allowedContentTypes: [.item]) { r in
                guard case .success(let url) = r else { return }
                let ok = url.startAccessingSecurityScopedResource()
                defer { if ok { url.stopAccessingSecurityScopedResource() } }
                // No key is this big: the rest of a wrong file isn't read.
                guard let h = try? FileHandle(forReadingFrom: url), let data = try? h.read(upToCount: 1 << 20) else {
                    error = t("Couldn’t read that file. Check that you can open it, then try again.")
                    return
                }
                (pasted, locked, passphrase, file) = ("", false, "", String(decoding: data, as: UTF8.self))
                read()
            }
        }
        #if os(macOS)
        .frame(width: 480, height: 420)
        #endif
        .onAppear {
            if case .passphrase = sshImport(text: now, passphrase: "") { (file, locked, onPassphrase) = (now, true, true) }
        }
    }

    private func read() {
        guard !reading else { return }
        (reading, error) = (true, nil)
        let (text, secret) = (file ?? pasted, locked ? passphrase : "")
        Task {
            // A passphrase is made slow to try.
            let r = await Task.detached { sshImport(text: text, passphrase: secret) }.value
            reading = false
            switch r {
            case .key(let key):
                put(key)
                dismiss()
            case .passphrase(let wrong):
                if wrong { error = t("That isn't this key's passphrase.") }
                locked = true
                onPassphrase = true
            case .refused(let why): error = t(why)
            }
        }
    }
}

/// On an item's page: the public key and fingerprint worked out from its private key, where the item has none, and the
/// key as a file. Nothing for an item without a private key that can be read.
struct SSHKeyRows: View {
    @EnvironmentObject var model: AppModel
    let d: ItemData
    @Binding var largeType: String?
    @State private var asking = false
    @State private var file: ExportFile?

    var body: some View {
        if let k = sshShown(item: d) {
            Section {
                if let p = k.publicKey { FieldRow(label: t("Public key"), value: p, kind: "text", largeType: $largeType) }
                if let f = k.fingerprint { FieldRow(label: t("Fingerprint"), value: f, kind: "text", largeType: $largeType) }
                Button { asking = true } label: { Label("Save private key…", systemImage: "square.and.arrow.down") }
                    .buttonStyle(.borderless)
                    .foregroundStyle(Palette.accent)
                    .frame(minHeight: 32)
                    .listRowBackground(Palette.surface)
                    .alert("Save the private key as a file?", isPresented: $asking) {
                        Button("Cancel", role: .cancel) {}
                        Button("Save file…") {
                            guard let key = sshFile(item: d) else { return }
                            file = ExportFile(name: k.fileName, data: Data(key.utf8), ownerOnly: true)
                        }
                    } message: { Text("The file has no passphrase, so anyone who opens it can use the key. The copy in Plaintext stays encrypted.") }
                    .fileExporter(isPresented: Binding(get: { file != nil }, set: { if !$0 { file = nil } }), document: file, contentType: .data, defaultFilename: file?.name) { r in
                        file = nil
                        if case .failure(let e) = r, (e as? CocoaError)?.code != .userCancelled { model.show(e) }
                    }
            }
        }
    }
}
