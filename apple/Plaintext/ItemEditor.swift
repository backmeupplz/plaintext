import SwiftUI

/// Add or edit an item: kind picker for new ones, built-in fields, sections,
/// the generator. Save is always visible; unsaved changes prompt.
struct ItemEditor: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let request: EditorRequest
    @State private var d: ItemData
    @State private var original: ItemData
    @State private var account: String
    @State private var vault: String
    @State private var pickingKind: Bool
    @State private var confirmDiscard = false
    @State private var scanning = false
    @State private var busy = false
    @State private var error: String?
    @State private var tagText: String
    @State private var reveal = true
    /// A new item's id, made up front: a save the server refused still leaves the
    /// item on this device, and saving again must edit it rather than add another.
    @State private var newId = newItemId()
    /// A failed save still left the new item on this device in this vault, so the
    /// vault can't change anymore (saving again elsewhere would make a second copy).
    @State private var tried = false

    init(request: EditorRequest) {
        self.request = request
        _d = State(initialValue: request.data)
        _original = State(initialValue: request.data)
        _account = State(initialValue: request.account)
        _vault = State(initialValue: request.vault)
        _pickingKind = State(initialValue: request.item == nil)
        _tagText = State(initialValue: request.data.tags.joined(separator: ", "))
        _reveal = State(initialValue: request.item == nil)
    }

    private var dirty: Bool { d != original || tagText != original.tags.joined(separator: ", ") }
    private var hasLogin: Bool { ["login", "password"].contains(d.kind) || !d.username.isEmpty || !d.password.isEmpty }

    var body: some View {
        NavigationStack {
            Group {
                if pickingKind { KindPicker { kind in choose(kind) } } else { form }
            }
            .navigationTitle(request.item == nil ? "New \(kindName(d.kind))" : "Edit")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    // Not mid-save: its outcome needs this sheet to show in.
                    Button("Cancel") { if dirty && !pickingKind { confirmDiscard = true } else { dismiss() } }.disabled(busy)
                }
                ToolbarItem(placement: .confirmationAction) {
                    if busy {
                        ProgressView().controlSize(.small)
                    } else {
                        Button("Save", action: save).disabled(pickingKind || d.title.trimmingCharacters(in: .whitespaces).isEmpty).keyboardShortcut("s")
                    }
                }
            }
            .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
                Button("Discard changes", role: .destructive) { dismiss() }
                Button("Keep editing", role: .cancel) {}
            }
        }
        .interactiveDismissDisabled(dirty || busy)
        // Another app is handing its items over: make room for that sheet unless
        // there's something to save. Otherwise it shows after Save or Cancel.
        .onChange(of: model.exchangeToken) { _, t in if t != nil && !busy && !(dirty && !pickingKind) { dismiss() } }
        .sheet(isPresented: $scanning) {
            CodeScanner(title: "Add a one-time code", prompt: "Scan the QR code the website shows when you turn on two-factor authentication.") { code in
                guard totpCode(spec: code) != nil else { return "That isn't a one-time code setup." }
                d.totp = code
                return nil
            }
        }
    }

    private var form: some View {
        Form {
            Section {
                TextField("Title", text: $d.title).font(.title3.weight(.semibold))
                if request.item == nil && !tried {
                    Picker("Vault", selection: Binding(get: { "\(account)/\(vault)" }, set: { v in
                        let p = v.split(separator: "/").map(String.init)
                        (account, vault) = (p[0], p[1])
                    })) {
                        ForEach(model.vaults.filter { $0.role != nil && $0.role != .reader }, id: \.key) { v in
                            Text(model.accounts.count > 1 ? "\(v.name) (\(model.account(v.accountId)?.username ?? ""))" : v.name).tag(v.key)
                        }
                    }
                }
            }
            if hasLogin {
                Section {
                    TextField("Username", text: $d.username).plainInput()
                    PasswordEditor(password: $d.password, reveal: $reveal)
                }
                Section("Websites") {
                    ForEach(d.urls.indices, id: \.self) { i in
                        HStack {
                            TextField("https://example.com", text: $d.urls.element(i, or: "")).plainInput().urlKeyboard()
                            Button { d.urls.remove(at: i) } label: { Image(systemName: "minus.circle.fill").foregroundStyle(Palette.danger) }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Remove website")
                        }
                    }
                    Button { d.urls.append("") } label: { Label("Add website", systemImage: "plus") }
                }
                Section("One-time code") {
                    TextField("Paste an otpauth:// link or the setup key", text: $d.totp).plainInput().font(.body.monospaced())
                    if !d.totp.isEmpty && totpCode(spec: d.totp) == nil { Note(text: "That isn't a valid one-time code setup.") }
                    Button { scanning = true } label: { Label("Scan QR code", systemImage: "qrcode.viewfinder") }
                }
            }
            ForEach(d.sections.indices, id: \.self) { si in
                Section {
                    TextField("Section name", text: $d.sections[si].title).font(.subheadline.weight(.semibold))
                    ForEach(d.sections[si].fields.indices, id: \.self) { fi in
                        FieldEditor(field: $d.sections[si].fields.element(fi, or: FieldData(label: "", kind: "text", value: "", extraJson: ""))) { d.sections[si].fields.remove(at: fi) }
                    }
                    .onMove { d.sections[si].fields.move(fromOffsets: $0, toOffset: $1) }
                    Menu {
                        ForEach(FieldEditor.kinds, id: \.0) { k in
                            Button(k.1) { d.sections[si].fields.append(FieldData(label: k.1, kind: k.0, value: "", extraJson: "")) }
                        }
                    } label: { Label("Add field", systemImage: "plus") }
                }
            }
            Section {
                Button { d.sections.append(SectionData(title: "", fields: [FieldData(label: "Label", kind: "text", value: "", extraJson: "")])) } label: {
                    Label("Add section", systemImage: "rectangle.stack.badge.plus")
                }
            }
            Section("Notes") {
                TextEditor(text: $d.notes).frame(minHeight: 100).font(.body)
                Toggle("Hide notes until revealed", isOn: $d.concealNotes)
            }
            Section("Tags") {
                TextField("work, finance", text: $tagText).plainInput()
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        // Here, not on the banner, which this sheet covers; pinned, wherever the form is scrolled.
        .safeAreaInset(edge: .bottom) {
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger).padding().frame(maxWidth: .infinity, alignment: .leading).background(Palette.bg) }
        }
    }

    private func choose(_ kind: String) {
        let title = d.title
        d = itemTemplate(kind: kind)
        d.title = title
        if kind == "login" || kind == "password" {
            d.password = generateFor(.item, prefill: true)
        }
        original = d
        withAnimation { pickingKind = false }
    }

    private func save() {
        var data = d
        data.tags = tagText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        data.title = data.title.trimmingCharacters(in: .whitespaces)
        busy = true
        error = nil
        let (a, v, id, newId) = (account, vault, request.item, newId)
        Task {
            defer { busy = false }
            do {
                if let id {
                    _ = try await model.call { try $0.putItem(account: a, vault: v, id: id, item: data) }
                } else {
                    try await model.call { try $0.addItem(account: a, vault: v, id: newId, item: data) }
                }
                model.reload()
                model.selection = ItemRef(account: a, vault: v, item: id ?? newId).id
                model.flash("Saved")
                dismiss()
            } catch {
                if id == nil, (try? model.core.item(account: a, vault: v, id: newId)) != nil { tried = true }
                self.error = errorText(error)
            }
        }
    }
}

/// Typing a title right away makes a login; otherwise pick a kind.
struct KindPicker: View {
    let pick: (String) -> Void

    var body: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 104), spacing: 12)], spacing: 12) {
                ForEach(itemKinds(), id: \.id) { k in
                    Button { pick(k.id) } label: {
                        VStack(spacing: 8) {
                            Image(systemName: kindIcon(k.id)).font(.title2).foregroundStyle(Palette.accent)
                            Text(k.name).font(.footnote.weight(.medium)).foregroundStyle(Palette.fg).multilineTextAlignment(.center).lineLimit(2)
                        }
                        .frame(maxWidth: .infinity, minHeight: 92)
                        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(k.id == "login" ? Palette.accent : Palette.line))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(16)
        }
        .background(Palette.bg)
    }
}

/// The password field: refresh makes a new one from the last generator
/// settings, the wand opens the generator.
struct PasswordEditor: View {
    @Binding var password: String
    @Binding var reveal: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Group {
                    if reveal { RevealedPassword(title: "Password", text: $password) } else { SecureField("Password", text: $password) }
                }
                .plainInput()
                // The vault's passwords stay out of iCloud Keychain: with the app's associated domain, iOS would offer
                // to save them for vault.getplaintext.org, or a "Strong Password" of its own (DESIGN "What Apple allows").
                .textContentType(.oneTimeCode)
                .font(.body.monospaced())
                Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                    .accessibilityLabel(reveal ? "Hide password" : "Show password")
                Button {
                    password = generateFor(.item)
                    reveal = true
                } label: { Image(systemName: "arrow.clockwise") }
                    .accessibilityLabel("Replace with a new password")
                GenerateOne(scope: .item) {
                    password = $0
                    reveal = true
                }
            }
            .buttonStyle(.borderless)
            StrengthMeter(password: password)
        }
    }
}

struct FieldEditor: View {
    @Binding var field: FieldData
    let remove: () -> Void
    @State private var reveal = false

    static let kinds: [(String, String)] = [
        ("text", "Text"), ("concealed", "Password"), ("email", "Email"), ("url", "URL"), ("phone", "Phone"), ("date", "Date"),
        ("month_year", "Month and year"), ("address", "Address"), ("otp", "One-time code"), ("card_number", "Card number"), ("ssh_key", "SSH key"),
    ]

    private var secret: Bool { ["concealed", "ssh_key"].contains(field.kind) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                TextField("Label", text: $field.label).font(.caption).foregroundStyle(Palette.muted)
                Menu {
                    Picker("Type", selection: $field.kind) {
                        ForEach(Self.kinds, id: \.0) { Text($0.1).tag($0.0) }
                        if !Self.kinds.contains(where: { $0.0 == field.kind }) { Text(field.kind).tag(field.kind) }
                    }
                    Button(role: .destructive, action: remove) { Label("Remove field", systemImage: "trash") }
                } label: {
                    Image(systemName: "ellipsis.circle").foregroundStyle(Palette.muted)
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .accessibilityLabel("Field options")
            }
            HStack {
                Group {
                    if secret && !reveal {
                        SecureField("Value", text: $field.value)
                    } else if field.kind == "ssh_key" || field.kind == "address" {
                        TextField("Value", text: $field.value, axis: .vertical)
                    } else if secret {
                        RevealedPassword(title: "Value", text: $field.value)
                    } else {
                        TextField("Value", text: $field.value)
                    }
                }
                .plainInput()
                .textContentType(secret ? .oneTimeCode : nil) // out of AutoFill, as the password above
                .font(secret || field.kind == "card_number" ? .body.monospaced() : .body)
                if secret {
                    Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                        .buttonStyle(.borderless)
                        .accessibilityLabel(reveal ? "Hide" : "Reveal")
                }
                if field.kind == "concealed", field.label.localizedCaseInsensitiveContains("password") {
                    GenerateOne(scope: .item) {
                        field.value = $0
                        reveal = true
                    }
                }
            }
        }
    }
}

extension Binding {
    /// One element of an array, safe to read after it's removed: a row that
    /// SwiftUI is still tearing down reads its old index once more.
    func element<E>(_ i: Int, or fallback: E) -> Binding<E> where Value == [E] {
        Binding<E>(get: { i < wrappedValue.count ? wrappedValue[i] : fallback }, set: { if i < wrappedValue.count { wrappedValue[i] = $0 } })
    }
}
