import SwiftUI

/// An item template someone made, with the vault it's in (DESIGN "Item templates").
struct OwnTemplate: Identifiable, Equatable {
    let vault: VaultInfo
    let t: TemplateData
    var id: String { vault.key + "/" + t.id }
    var canEdit: Bool { vault.role.map { $0 != .reader } ?? false }
}

/// A template to make or change (`TemplateEditor`).
struct TemplateRequest: Identifiable {
    let id = UUID()
    var account: String
    var vault: String
    var template: TemplateData
    var isNew: Bool
}

extension AppModel {
    /// Every vault's templates by name, one in a vault two accounts here share only once.
    var templates: [OwnTemplate] {
        var seen: [String: OwnTemplate] = [:]
        for v in vaults {
            for t in v.templates {
                let own = OwnTemplate(vault: v, t: t), key = v.id + "/" + t.id
                if seen[key].map({ own.canEdit && !$0.canEdit }) ?? true { seen[key] = own }
            }
        }
        return seen.values.sorted { ($0.t.name.lowercased(), $0.id) < ($1.t.name.lowercased(), $1.id) }
    }

    /// Send a template saved or deleted on this device. Offline it waits for the next sync; a refusal is on the banner.
    func pushTemplates(account: String, vault: String) {
        let gen = lockGen
        Task {
            do {
                try await call { try $0.pushVault(account: account, vault: vault) }
                if gen == lockGen { reload() }
            } catch { if gen == lockGen { show(error) } }
        }
    }

    func deleteTemplate(_ o: OwnTemplate) {
        let (a, v, id) = (o.vault.accountId, o.vault.id, o.t.id)
        Task {
            do {
                try await call { try $0.deleteTemplate(account: a, vault: v, id: id) }
                reload()
                pushTemplates(account: a, vault: v)
            } catch { show(error) }
        }
    }
}

/// *New template*, *Edit template* and *Save as template*: its name, picture, vault, and its fields with their types.
struct TemplateEditor: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let request: TemplateRequest
    @State private var d: TemplateData
    @State private var account: String
    @State private var vault: String
    @State private var busy = false
    @State private var error: String?
    @State private var confirmDiscard = false

    init(request: TemplateRequest) {
        self.request = request
        _d = State(initialValue: request.template)
        _account = State(initialValue: request.account)
        _vault = State(initialValue: request.vault)
    }

    private var dirty: Bool { d != request.template }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Name", text: $d.name).upTo(60, $d.name).font(.title3.weight(.semibold))
                    if request.isNew {
                        Picker("Vault", selection: Binding(get: { "\(account)/\(vault)" }, set: { v in
                            let p = v.split(separator: "/").map(String.init)
                            (account, vault) = (p[0], p[1])
                        })) {
                            ForEach(model.vaults.filter { $0.role != nil && $0.role != .reader }, id: \.key) { v in
                                Text(model.accounts.count > 1 ? "\(vaultName(v.name)) (\(model.account(v.accountId)?.username ?? ""))" : vaultName(v.name)).tag(v.key)
                            }
                        }
                    }
                } footer: {
                    VStack(alignment: .leading, spacing: 6) {
                        if !d.kind.isEmpty { Text(verbatim: t("Items made from it are of the kind {kind}.", ["kind": kindName(d.kind)])) }
                        Text(verbatim: request.isNew ? t("Everyone in this vault can use it.") : t("Items already made from it don’t change."))
                    }
                }
                Section("Icon") { IconGrid(kind: d.kind, icon: $d.icon) }
                ForEach(d.sections.indices, id: \.self) { si in
                    Section {
                        TextField("Section name", text: $d.sections.element(si, or: SectionData(title: "", fields: [])).title).upTo(100, $d.sections.element(si, or: SectionData(title: "", fields: [])).title).font(.subheadline.weight(.semibold))
                        ForEach(d.sections[si].fields.indices, id: \.self) { fi in
                            row($d.sections.element(si, or: SectionData(title: "", fields: [])).fields.element(fi, or: FieldData(label: "", kind: "text", value: "", extraJson: ""))) {
                                d.sections[si].fields.remove(at: fi)
                                if d.sections[si].fields.isEmpty { d.sections.remove(at: si) }
                            }
                        }
                        .onMove { d.sections[si].fields.move(fromOffsets: $0, toOffset: $1) }
                        Menu {
                            ForEach(FieldEditor.kinds, id: \.0) { k in
                                Button(k.2) { d.sections[si].fields.append(FieldData(label: k.1, kind: k.0, value: "", extraJson: "")) }
                            }
                        } label: { Label("Add field", systemImage: "plus") }
                    }
                }
                Section {
                    Button { d.sections.append(SectionData(title: "", fields: [FieldData(label: "Label", kind: "text", value: "", extraJson: "")])) } label: {
                        Label("Add section", systemImage: "rectangle.stack.badge.plus")
                    }
                } footer: {
                    if ["login", "password"].contains(d.kind) { Text("The username, password, websites and one-time code are always there.") }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .background(Palette.bg)
            .disabled(busy)
            .safeAreaInset(edge: .bottom) {
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger).padding().frame(maxWidth: .infinity, alignment: .leading).background(Palette.bg) }
            }
            .navigationTitle(request.isNew ? t("New template") : t("Edit template"))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { if dirty { confirmDiscard = true } else { dismiss() } }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save", action: save)
                        .disabled(busy || d.name.trimmingCharacters(in: .whitespaces).isEmpty)
                        .keyboardShortcut("s")
                }
            }
            .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
                Button("Discard changes", role: .destructive) { dismiss() }
                Button("Keep editing", role: .cancel) {}
            }
        }
        .interactiveDismissDisabled(dirty || busy)
        .holdsLinks()
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 560)
        #endif
    }

    private func row(_ f: Binding<FieldData>, remove: @escaping () -> Void) -> some View {
        HStack {
            TextField("Label", text: f.label).upTo(100, f.label)
            Picker("Type", selection: f.kind) {
                ForEach(FieldEditor.kinds, id: \.0) { Text($0.2).tag($0.0) }
                if !FieldEditor.kinds.contains(where: { $0.0 == f.wrappedValue.kind }) { Text(verbatim: f.wrappedValue.kind.replacingOccurrences(of: "_", with: " ")).tag(f.wrappedValue.kind) }
            }
            .labelsHidden()
            .fixedSize()
            Button(action: remove) { Image(systemName: "minus.circle.fill").foregroundStyle(Palette.danger) }
                .buttonStyle(.borderless)
                .accessibilityLabel("Remove field")
        }
    }

    /// Kept on this device first, which is quick, then sent while the sheet is gone (DESIGN "Saving an item").
    private func save() {
        let (a, v, template, gen) = (account, vault, d, model.lockGen)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.call { try $0.saveTemplate(account: a, vault: v, template: template) }
                guard gen == model.lockGen else { return }
                model.reload()
                model.flash(t("Saved"))
                dismiss()
                model.pushTemplates(account: a, vault: v)
            } catch { self.error = errorText(error) }
        }
    }
}

/// The pictures to pick from: the kind's own first.
private struct IconGrid: View {
    let kind: String
    @Binding var icon: String

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 44), spacing: 8)], spacing: 8) {
            ForEach([KindInfo(id: "", name: "")] + templateIcons(), id: \.id) { i in
                let on = icon == i.id
                Button { icon = i.id } label: {
                    Image(systemName: kindIcon(kind, i.id))
                        .font(.title3)
                        .foregroundStyle(on ? Palette.accentFg : Palette.accent)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(on ? Palette.accent : Palette.surface, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(i.id.isEmpty ? t("The kind’s own icon") : t(i.name))
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(.vertical, 4)
    }
}
