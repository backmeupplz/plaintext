import SwiftUI

/// Add or edit an item: kind picker for new ones, built-in fields, sections,
/// the generator. Save is always visible; unsaved changes prompt.
struct ItemEditor: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let request: EditorRequest
    @State private var d: ItemData
    /// Each field's id, in `d.sections`' order: a row goes by its field, not by its place, so whether it's revealed stays
    /// with that field when another is removed or moved.
    @State private var ids: [[UUID]]
    @State private var original: ItemData
    @State private var account: String
    @State private var vault: String
    @State private var pickingKind: Bool
    @State private var confirmDiscard = false
    @State private var scanning = false
    @State private var error: String?
    @State private var tagText: String
    @State private var reveal = true
    /// A new item's id, made up front (kept when a refused Save opens the editor again).
    @State private var newId: String
    @State private var saved = false
    /// An SSH key is being made: saving now would leave it out.
    @State private var making = false
    /// The section to take off, once they say so.
    @State private var removing: Int?

    init(request: EditorRequest) {
        self.request = request
        let data = Self.parted(request.data)
        _d = State(initialValue: data)
        _ids = State(initialValue: Self.ids(data.sections))
        _original = State(initialValue: request.original.map(Self.parted) ?? data)
        _newId = State(initialValue: request.newId ?? newItemId())
        _error = State(initialValue: request.error)
        _account = State(initialValue: request.account)
        _vault = State(initialValue: request.vault)
        _pickingKind = State(initialValue: request.item == nil && request.newId == nil)
        _tagText = State(initialValue: request.data.tags.joined(separator: ", "))
        _reveal = State(initialValue: request.item == nil)
    }

    private var dirty: Bool { d != original || tagText != original.tags.joined(separator: ", ") }
    private var hasLogin: Bool { ["login", "password"].contains(d.kind) || !d.username.isEmpty || !d.password.isEmpty }

    var body: some View {
        NavigationStack {
            Group {
                if pickingKind { KindPicker(account: account, vault: vault, pick: choose) } else { form }
            }
            .navigationTitle(request.item == nil ? t("New {kind}", ["kind": kindName(d.kind)]) : t("Edit"))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", action: leave)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save", action: save)
                        .disabled(pickingKind || making || d.title.trimmingCharacters(in: .whitespaces).isEmpty)
                        .keyboardShortcut("s")
                }
            }
            .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
                Button("Discard changes", role: .destructive) { dismiss() }
                Button("Keep editing", role: .cancel) { if model.linkFound { model.dropLink() } }
            }
        }
        .interactiveDismissDisabled(dirty)
        // Another app is handing its items over: make room for that sheet unless
        // there's something to save. Otherwise it shows after Save or Cancel.
        .onChanged(of: model.exchangeToken) { _, t in if t != nil && !(dirty && !pickingKind) { dismiss() } }
        // An item link was opened: its item shows once this closes (`AppModel.followLink`), so the same question.
        .onChanged(of: model.linkFound, initial: true) { _, found in if found { leave() } }
        .sheet(isPresented: $scanning) {
            CodeScanner(title: t("Add a one-time code"), prompt: t("Scan the QR code the website shows when you turn on two-factor authentication.")) { code in
                guard totpCode(spec: code) != nil else { return t("That isn't a one-time code setup.") }
                d.totp = code
                return nil
            }
            .holdsLinks()
        }
    }

    private func leave() {
        if dirty && !pickingKind { confirmDiscard = true } else { dismiss() }
    }

    /// The item's website, for the generator's history.
    private var site: String { d.urls.first { !$0.trimmingCharacters(in: .whitespaces).isEmpty } ?? "" }

    private var form: some View {
        Form {
            Section {
                TextField("Title", text: $d.title).font(.title3.weight(.semibold))
                if request.item == nil {
                    Picker("Vault", selection: Binding(get: { "\(account)/\(vault)" }, set: { v in
                        let p = v.split(separator: "/").map(String.init)
                        (account, vault) = (p[0], p[1])
                    })) {
                        ForEach(model.vaults.filter { $0.role != nil && $0.role != .reader }, id: \.key) { v in
                            Text(model.accounts.count > 1 ? "\(vaultName(v.name)) (\(model.account(v.accountId)?.username ?? ""))" : vaultName(v.name)).tag(v.key)
                        }
                    }
                }
            }
            if hasLogin {
                Section {
                    HStack {
                        TextField("Username", text: $d.username).plainInput()
                        GenerateUsername(site: site) { d.username = $0 }
                    }
                    PasswordEditor(password: $d.password, reveal: $reveal, site: site)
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
                    Toggle(isOn: $d.exactHost) {
                        Text("Fill only on this subdomain")
                        Text("A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com.")
                    }
                }
                Section("One-time code") {
                    TextField("Paste an otpauth:// link or the setup key", text: $d.totp).plainInput().font(.body.monospaced())
                    if !d.totp.isEmpty && totpCode(spec: d.totp) == nil { Note(text: t("That isn't a valid one-time code setup.")) }
                    Button { scanning = true } label: { Label("Scan QR code", systemImage: "qrcode.viewfinder") }
                }
            }
            ForEach(d.sections.indices, id: \.self) { si in
                Section {
                    HStack {
                        TextField("Section name", text: $d.sections.element(si, or: SectionData(title: "", fields: [])).title).font(.subheadline.weight(.semibold))
                        Button {
                            if si < d.sections.count, d.sections[si].fields.contains(where: { !$0.value.isEmpty }) { removing = si } else { removeSection(si) }
                        } label: { Image(systemName: "minus.circle.fill").foregroundStyle(Palette.danger) }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Remove section")
                            .confirmationDialog("Remove this section?", isPresented: Binding(get: { removing == si }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
                                Button("Remove section", role: .destructive) { removeSection(si) }
                            } message: { Text("This also removes the fields in it.") }
                    }
                    ForEach(si < ids.count ? ids[si] : [], id: \.self) { id in
                        FieldEditor(field: field(id), site: site, making: $making, numbered: { d.sections = fillCardType(kind: d.kind, sections: d.sections) }, fill: { was, key in
                            guard let (si, fi) = place(id) else { return }
                            d = sshFill(item: d, section: UInt32(si), field: UInt32(fi), was: was, privateKey: key)
                            ids = Self.ids(d.sections, ids)
                        }) {
                            guard let (si, fi) = place(id) else { return }
                            ids[si].remove(at: fi)
                            d.sections[si].fields.remove(at: fi)
                        }
                    }
                    .onMove {
                        d.sections[si].fields.move(fromOffsets: $0, toOffset: $1)
                        ids[si].move(fromOffsets: $0, toOffset: $1)
                    }
                    Menu {
                        ForEach(FieldEditor.kinds, id: \.0) { k in
                            Button(k.2) {
                                d.sections[si].fields.append(FieldData(label: k.1, kind: k.0, value: "", extraJson: ""))
                                let whole = d.sections.count
                                d = Self.parted(d)
                                // A card's address is a section of its own, so the ones after it moved.
                                ids = Self.ids(d.sections, d.sections.count == whole ? ids : [])
                            }
                        }
                    } label: { Label("Add field", systemImage: "plus") }
                }
            }
            Section {
                Button {
                    d.sections.append(SectionData(title: "", fields: [FieldData(label: "Label", kind: "text", value: "", extraJson: "")]))
                    ids = Self.ids(d.sections, ids)
                } label: {
                    Label("Add section", systemImage: "rectangle.stack.badge.plus")
                }
            }
            Section("Notes") {
                TextEditor(text: $d.notes).frame(minHeight: 100).font(.body)
                Toggle("Hide notes until revealed", isOn: $d.concealNotes)
            }
            Section("Tags") {
                TagField(t("work, finance"), text: $tagText)
            }
        }
        .formStyle(.grouped)
        .revealsTags()
        .scrollContentBackground(.hidden)
        .background(Palette.bg)
        // Here, not on the banner, which this sheet covers; pinned, wherever the form is scrolled.
        .safeAreaInset(edge: .bottom) {
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger).padding().frame(maxWidth: .infinity, alignment: .leading).background(Palette.bg) }
        }
    }

    /// A card's address in its separate fields, one from before they were, or just added.
    private static func parted(_ d: ItemData) -> ItemData {
        var d = d
        d.sections = splitAddress(kind: d.kind, sections: d.sections)
        return d
    }

    /// `had` with an id for every field that has none: new ones come last, in their section and in the item.
    private static func ids(_ sections: [SectionData], _ had: [[UUID]] = []) -> [[UUID]] {
        sections.enumerated().map { i, s in
            let had = i < had.count ? had[i] : []
            return had + s.fields.dropFirst(had.count).map { _ in UUID() }
        }
    }

    /// Where the field with this id is now: its section and its place there. Nil once it's gone.
    private func place(_ id: UUID) -> (Int, Int)? {
        for (si, s) in ids.enumerated() { if let fi = s.firstIndex(of: id) { return (si, fi) } }
        return nil
    }

    /// The field with this id. A row that SwiftUI is still tearing down reads and writes its own once more: it's gone by
    /// then, and the one in its place isn't it.
    private func field(_ id: UUID) -> Binding<FieldData> {
        Binding(get: {
            place(id).map { d.sections[$0].fields[$1] } ?? FieldData(label: "", kind: "text", value: "", extraJson: "")
        }, set: {
            if let (si, fi) = place(id) { d.sections[si].fields[fi] = $0 }
        })
    }

    private func removeSection(_ si: Int) {
        // The row that asks goes with its section, before it says it's done asking.
        removing = nil
        guard si < d.sections.count else { return }
        ids.remove(at: si)
        d.sections.remove(at: si)
    }

    private func choose(_ new: ItemData) {
        let new = Self.parted(new)
        let title = d.title
        d = new
        ids = Self.ids(new.sections)
        d.title = title
        if new.kind == "login" || new.kind == "password" {
            d.password = generateFor(.item, prefill: true)
        }
        original = d
        withAnimation { pickingKind = false }
    }

    private func save() {
        var data = d
        data.tags = tagText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        data.title = data.title.trimmingCharacters(in: .whitespaces)
        let (a, v, id, newId, original, model, rid) = (account, vault, request.item, newId, original, model, request.id)
        let gen = model.lockGen
        // One Save: a second ⌘S while the sheet goes would save (and push) it twice.
        guard !saved else { return }
        saved = true
        if model.linkFound { model.dropLink() }
        model.savingHere += 1
        // Saved on this device first (no request: milliseconds), so the editor closes at once and the list shows the
        // change; the server gets it in the background (`pushVault`), which never holds the window or the next action
        // up. Over a slow link the old Save waited a pull and a push (DESIGN "Saving an item").
        dismiss()
        Task { @MainActor in
            do {
                defer { model.savingHere -= 1 }
                try await model.call { try $0.saveHere(account: a, vault: v, id: id ?? newId, fresh: id == nil, item: data) }
            } catch {
                // Locked meanwhile (before it was kept): nothing shows over the lock screen, the unlock says so. (Here and
                // below not `lockedSince`, which would close an account an unlock is just opening.)
                if gen != model.lockGen { return model.saveCutOff(a) }
                model.savesRefused += 1
                // Another editor opened meanwhile: that one stays, and the banner says why this one wasn't kept.
                if let open = model.editor, open.id != rid { return model.show(error) }
                // Not kept here (a vault this device knows is read-only, say): the editor again, with what was typed.
                model.editor = EditorRequest(account: a, vault: v, item: id, data: data, newId: id == nil ? newId : nil, original: original, error: errorText(error))
                return
            }
            // Locked meanwhile: it's kept, and goes out with the unlock's sync. Unlocked again already, that sync may have
            // passed its vault, so it's shown and sent here all the same, without opening it over what's there now.
            let cut = gen != model.lockGen
            if cut, model.locked || model.account(a) == nil { return }
            model.reload()
            if !cut {
                model.open(ItemRef(account: a, vault: v, item: id ?? newId).id)
                model.flash(t("Saved"))
                model.wentWell()
            }
            let now = model.lockGen
            // Offline it waits for the next sync; the server refusing it (out of storage, a vault now read-only) is
            // said on the banner, and the change stays here as an offline one does.
            do {
                try await model.call { try $0.pushVault(account: a, vault: v) }
                if now == model.lockGen { model.reload() }
            } catch {
                if now == model.lockGen { model.show(error) }
            }
        }
    }
}

/// A site's *Open in authenticator app* (DESIGN "One-time code links"): the login the code goes in, the likeliest first.
/// The editor takes this one's place in the sheet with it, and nothing is saved until Save.
struct CodePicker: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let link: String
    @State private var query = ""
    @State private var editing: EditorRequest?

    var body: some View {
        if let editing { ItemEditor(request: editing) } else { picker }
    }

    private var picker: some View {
        // Read again after each sync (the items come from Rust, which the model doesn't watch).
        let _ = model.reloads
        let setup = codeSetup(link: link)
        let who = [setup?.issuer ?? "", setup?.account ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")
        let found = model.core.codeLogins(link: link, query: query)
        return NavigationStack {
            List {
                Section {
                    VStack(alignment: .leading, spacing: 4) {
                        if !who.isEmpty { Text(verbatim: who).font(.headline).foregroundStyle(Palette.fg) }
                        Text("Choose a login to add it to, then save.").foregroundStyle(Palette.muted)
                    }
                    Button { pick(nil) } label: { Label("New login", systemImage: "plus") }
                }
                Section {
                    TextField("Search logins", text: $query).plainInput()
                        #if os(macOS)
                        .textFieldStyle(.roundedBorder) // bare, a list's field looks like a heading
                        #endif
                    if found.isEmpty && !query.isEmpty { Text("No matches").foregroundStyle(Palette.muted) }
                    ForEach(found, id: \.key) { s in
                        Button { pick(s) } label: { ItemRow(item: s, vault: true) }.buttonStyle(.plain)
                    }
                }
            }
            // As the editor that takes its place.
            .scrollContentBackground(.hidden)
            .background(Palette.bg)
            .navigationTitle("Add a one-time code")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        // Another link was opened: nothing here to lose.
        .onChanged(of: model.linkFound, initial: true) { _, found in if found { dismiss() } }
    }

    private func pick(_ s: ItemSummary?) {
        guard var e = model.addCode(link, to: s) else { return }
        // Still the sheet that's open: a refused Save tells it from another editor by this.
        if let open = model.editor { e.id = open.id }
        editing = e
    }
}

/// Typing a title right away makes a login; otherwise pick a kind, or one of the vaults' own templates.
struct KindPicker: View {
    @EnvironmentObject var model: AppModel
    /// Where a new template goes unless they choose another vault.
    let account: String
    let vault: String
    let pick: (ItemData) -> Void
    @State private var editing: TemplateRequest?
    @State private var deleting: OwnTemplate?

    private let columns = [GridItem(.adaptive(minimum: 104), spacing: 12)]

    var body: some View {
        let own = model.templates
        ScrollView {
            LazyVGrid(columns: columns, spacing: 12) {
                ForEach(itemKinds(), id: \.id) { k in
                    Button { pick(itemTemplate(kind: k.id)) } label: { tile(kindIcon(k.id), t(k.name), first: k.id == "login") }.buttonStyle(.plain)
                }
            }
            .padding(16)
            VStack(alignment: .leading, spacing: 12) {
                if !own.isEmpty { Text("Your templates").font(.headline).foregroundStyle(Palette.fg).accessibilityAddTraits(.isHeader) }
                LazyVGrid(columns: columns, spacing: 12) {
                    ForEach(own) { o in
                        Button { pick(itemFromTemplate(template: o.t)) } label: { tile(kindIcon(o.t.kind, o.t.icon), o.t.name, in: vaultName(o.vault.name)) }
                            .buttonStyle(.plain)
                            .overlay(alignment: .topTrailing) {
                                if o.canEdit {
                                    Menu { actions(o) } label: { Image(systemName: "ellipsis").foregroundStyle(Palette.muted).frame(width: 36, height: 32).contentShape(Rectangle()) }
                                        .menuStyle(.borderlessButton)
                                        .menuIndicator(.hidden)
                                        .fixedSize()
                                        .accessibilityLabel(t("Options for {name}", ["name": o.t.name]))
                                }
                            }
                            .contextMenu { if o.canEdit { actions(o) } }
                    }
                }
                Button {
                    editing = TemplateRequest(account: account, vault: vault, template: TemplateData(id: newItemId(), name: "", kind: "", icon: "", sections: [SectionData(title: "", fields: [FieldData(label: "Label", kind: "text", value: "", extraJson: "")])]), isNew: true)
                } label: { Label("New template", systemImage: "plus") }
                    .buttonStyle(.borderless)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.bottom, 16)
        }
        .background(Palette.bg)
        .sheet(item: $editing) { TemplateEditor(request: $0) }
        .confirmationDialog(t("Delete the template {name}?", ["name": deleting?.t.name ?? ""]), isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible, presenting: deleting) { o in
            Button("Delete", role: .destructive) { model.deleteTemplate(o) }
        } message: { o in
            Text(verbatim: o.vault.members.count > 1 ? t("Everyone in {vault} loses it. Items made from it stay as they are.", ["vault": vaultName(o.vault.name)]) : t("Items made from it stay as they are."))
        }
    }

    @ViewBuilder private func actions(_ o: OwnTemplate) -> some View {
        Button { editing = TemplateRequest(account: o.vault.accountId, vault: o.vault.id, template: o.t, isNew: false) } label: { Label("Edit", systemImage: "pencil") }
        Button(role: .destructive) { deleting = o } label: { Label("Delete", systemImage: "trash") }
    }

    private func tile(_ icon: String, _ name: String, in vault: String? = nil, first: Bool = false) -> some View {
        VStack(spacing: 8) {
            Image(systemName: icon).font(.title2).foregroundStyle(Palette.accent)
            VStack(spacing: 2) {
                Text(verbatim: name).font(.footnote.weight(.medium)).foregroundStyle(Palette.fg).multilineTextAlignment(.center).lineLimit(2)
                if let vault { Text(verbatim: vault).font(.caption2).foregroundStyle(Palette.muted).lineLimit(1) }
            }
        }
        .padding(.horizontal, 4)
        .frame(maxWidth: .infinity, minHeight: 92)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(first ? Palette.accent : Palette.line))
        .contentShape(Rectangle())
    }
}

/// The password field: refresh makes a new one from the last generator
/// settings, the wand opens the generator.
struct PasswordEditor: View {
    @EnvironmentObject var model: AppModel
    @Binding var password: String
    @Binding var reveal: Bool
    /// The item's website, for the generator's history.
    let site: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Group {
                    if reveal { RevealedPassword(title: t("Password"), text: $password) } else { SecureField("Password", text: $password) }
                }
                .plainInput()
                // The vault's passwords stay out of iCloud Keychain: with the app's associated domain, iOS would offer
                // to save them for vault.getplaintext.org, or a "Strong Password" of its own (DESIGN "What Apple allows").
                .textContentType(.oneTimeCode)
                .font(.body.monospaced())
                Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                    .accessibilityLabel(reveal ? t("Hide password") : t("Show password"))
                Button {
                    password = generateFor(.item)
                    model.core.recordGenerated(value: password, username: false, site: site)
                    reveal = true
                } label: { Image(systemName: "arrow.clockwise") }
                    .accessibilityLabel("Replace with a new password")
                GenerateOne(scope: .item, site: site) {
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
    /// The name and the date as they're being typed, and the name they're typed over.
    @State private var name: String?
    @State private var before = ""
    @State private var date: String?
    var site = ""
    @Binding var making: Bool
    /// A card's number changed: its network goes into the Type, unless that holds somebody's own word.
    var numbered: () -> Void = {}
    /// A private key's field: takes a new key (after the one it was asked for in place of), and the item's public key and
    /// fingerprint with it.
    let fill: (String, String) -> Void
    let remove: () -> Void
    @State private var reveal = false

    /// Kind, the label a new field gets (stored, so English), and its name as shown.
    static let kinds: [(String, String, String)] = [
        ("text", "Text", t("Text")), ("concealed", "Password", t("Password")), ("email", "Email", t("Email")), ("url", "URL", t("URL")),
        ("phone", "Phone", t("Phone")), ("date", "Date", t("Date")), ("month_year", "Month and year", t("Month and year")),
        ("address", "Address", t("Address")), ("location", "Location", t("Location")), ("otp", "One-time code", t("One-time code")),
        ("sign_in", "Sign in with", t("Sign in with")), ("card_number", "Card number", t("Card number")),
        ("ssh_key", "SSH key", t("SSH key")),
    ]

    private var secret: Bool { ["concealed", "ssh_key"].contains(field.kind) }

    /// A built-in name shows in the app's language, and stays in English unless someone changes it.
    private var label: Binding<String> {
        Binding(get: { name == field.label ? field.label : t(field.label) }, set: {
            if name != field.label { before = field.label }
            name = $0
            field.label = $0 == t(before) ? before : $0
        })
    }

    /// A date as the system writes it; the field keeps the one form every device reads, or what was typed as it is.
    private var day: Binding<String> {
        let sample = dateSample()
        func now() -> String {
            date.flatMap { dateTyped(kind: field.kind, text: $0, sample: sample) == field.value ? $0 : nil } ?? dateShown(kind: field.kind, value: field.value, sample: sample)
        }
        return Binding(get: now, set: {
            guard $0 != now() else { return }
            date = $0
            field.value = dateTyped(kind: field.kind, text: $0, sample: sample)
        })
    }

    /// Text that turns into a date's or a month's field is read as one typed there.
    private var kind: Binding<String> {
        Binding(get: { field.kind }, set: {
            field.kind = $0
            field.value = dateTyped(kind: $0, text: field.value, sample: dateSample())
        })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                TextField("Label", text: label).font(.caption).foregroundStyle(Palette.muted)
                Menu {
                    Picker("Type", selection: kind) {
                        ForEach(Self.kinds, id: \.0) { Text($0.2).tag($0.0) }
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
                    if secret && !reveal && field.value.contains("\n") {
                        // A secure field draws nothing for several lines, a private key's.
                        Text(verbatim: "••••••••••••").accessibilityLabel(t("Hidden")).frame(maxWidth: .infinity, alignment: .leading)
                    } else if secret && !reveal {
                        SecureField("Value", text: $field.value)
                    } else if field.kind == "ssh_key" || field.kind == "address" {
                        TextField("Value", text: $field.value, axis: .vertical)
                    } else if secret {
                        RevealedPassword(title: t("Value"), text: $field.value)
                    } else if field.kind == "date" || field.kind == "month_year" {
                        TextField("Value", text: day, prompt: Text(verbatim: dateHint(kind: field.kind, sample: dateSample())))
                    } else if field.kind == "card_number" {
                        // In the typing itself: a value that changes any other way leaves the Type alone.
                        TextField("Value", text: Binding(get: { field.value }, set: {
                            let was = field.value
                            field.value = $0
                            if $0 != was { numbered() }
                        }))
                    } else {
                        TextField(field.kind == "location" ? t("Address or coordinates") : t("Value"), text: $field.value)
                    }
                }
                .plainInput()
                .textContentType(secret ? .oneTimeCode : nil) // out of AutoFill, as the password above
                .font(secret || field.kind == "card_number" ? .body.monospaced() : .body)
                if secret {
                    Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                        .buttonStyle(.borderless)
                        .accessibilityLabel(reveal ? t("Hide") : t("Reveal"))
                }
                if field.kind == "sign_in" {
                    // The well-known ones to pick, or any other name typed.
                    Menu {
                        ForEach(signInProviders(), id: \.self) { name in Button(name) { field.value = name } }
                    } label: { Image(systemName: "chevron.up.chevron.down").foregroundStyle(Palette.muted) }
                        .menuStyle(.borderlessButton)
                        .fixedSize()
                        .accessibilityLabel("Choose a provider")
                }
                if field.kind == "concealed", field.label.localizedCaseInsensitiveContains("password") {
                    GenerateOne(scope: .item, site: site) {
                        field.value = $0
                        reveal = true
                    }
                }
            }
            if field.kind == "location" { LocationTools(value: $field.value) }
            if field.kind == "ssh_key" { SSHKeyTools(now: field.value, making: $making, put: fill) }
        }
    }
}

extension View {
    /// Keeps `text` within `n` characters, counted as the core does. In a change of its own: a binding that cut it as it's
    /// typed would leave the field showing all of it.
    func upTo(_ n: Int, _ text: Binding<String>) -> some View {
        onChanged(of: text.wrappedValue) {
            let now = text.wrappedValue
            if now.unicodeScalars.count > n { text.wrappedValue = String(String.UnicodeScalarView(now.unicodeScalars.prefix(n))) }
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

/// A field of tags separated by commas; while it has the keyboard, the tags in use that fit the one being typed are under
/// it, and picking one puts it there with a comma for the next.
struct TagField: View {
    @EnvironmentObject var model: AppModel
    let prompt: String
    @Binding var text: String
    @FocusState private var typing: Bool
    /// The chip the keyboard is on (a Mac's Tab, where the system goes through buttons too).
    @FocusState private var chip: String?
    @Environment(\.tagProxy) private var proxy
    @State private var chips = UUID()

    init(_ prompt: String, text: Binding<String>) {
        self.prompt = prompt
        _text = text
    }

    var body: some View {
        let tags = typing || chip != nil ? model.core.suggestTags(typed: text) : []
        TextField(prompt, text: $text).plainInput().focused($typing)
            .task(id: tags.isEmpty) {
                // The system keeps the field over the keyboard, not what's under it: once the keyboard is up.
                guard !tags.isEmpty, (try? await Task.sleep(for: .milliseconds(400))) != nil else { return }
                withAnimation { proxy?.scrollTo(chips) }
            }
        if !tags.isEmpty {
            Chips(inset: 0) {
                ForEach(tags, id: \.self) { tag in
                    Chip(name: tag) {
                        text = pickTag(typed: text, tag: tag)
                        typing = true
                        #if os(macOS)
                        Desktop.caretToEnd()
                        #endif
                    }
                    .focused($chip, equals: tag)
                }
            }
            .id(chips)
        }
    }
}

private extension EnvironmentValues {
    @Entry var tagProxy: ScrollViewProxy?
}

extension View {
    /// For a form with a `TagField`: brings its suggestions into view.
    func revealsTags() -> some View { ScrollViewReader { self.environment(\.tagProxy, $0) } }
}
