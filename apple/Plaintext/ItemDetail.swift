import SwiftUI
import UniformTypeIdentifiers

struct ItemDetail: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openURL) private var openURL
    @Environment(\.dismiss) private var dismiss
    @Environment(\.split) private var split
    let ref: ItemRef
    @State private var data: ItemData?
    /// The item `data` and the rest were read for. The Mac keeps this pane, its rows and toolbar for the next item opened
    /// (`SplitHome.detail`), and a closure made for the last one (an attachment's upload, say) still has its `ref`.
    @State private var shown: ItemRef?
    @State private var largeType: String?
    @State private var sharing = false
    @State private var moving = false
    @State private var exportFile: ExportFile?
    @State private var attaching = false
    /// The items an attachment is being added to. Like `working`, it's by item: the Mac keeps this pane for the next item
    /// opened, whose buttons don't wait for the last one's, and the last one's are still waiting when it's back.
    @State private var busy = Set<ItemRef>()
    /// The attachments being downloaded or removed and the passkeys being deleted, one at a time an item: "<item> <what>".
    @State private var working = Set<String>()
    private func doing(_ what: String) -> String { ref.id + " " + what }
    private var workingHere: Bool { working.contains { $0.hasPrefix(ref.id + " ") } }
    @State private var passkeys: ItemPasskeys?
    @State private var history: [HistoryEntry] = []
    @State private var removingPasskey: PasskeyData?
    @State private var related: [ItemSummary] = []
    @State private var relating = false
    @State private var templating: TemplateRequest?

    private var summary: ItemSummary? { model.summary(ref.id) }
    private var vault: VaultInfo? { model.vault(ref) }
    private var canWrite: Bool { vault?.role.map { $0 != .reader } ?? false }
    /// In Recently Deleted: it can be restored or deleted for good, not changed.
    private var trashed: Bool { (data?.trashed ?? 0) > 0 }
    private var canEdit: Bool { canWrite && !trashed }
    private var findings: WatchItem? { model.watch.first { $0.accountId == ref.account && $0.vaultId == ref.vault && $0.id == ref.item } }

    var body: some View {
        Group {
            if let d = data {
                ScrollViewReader { proxy in
                List {
                    header(d)
                    if trashed {
                        Section {
                            Label(t("Deleted {date}. It’s deleted for good 30 days after that.", ["date": date(d.trashed)]), systemImage: "trash").foregroundStyle(Palette.muted)
                        }
                    }
                    if findings != nil || model.breached[ref.id] != nil {
                        Section {
                            // Dismiss: where the item can be edited (UI.md "Watchtower" → Dismissing).
                            WatchBanner(item: findings, breached: model.breached[ref.id], onDismiss: canEdit ? { model.dismiss($0, ref, title: d.title, true) } : nil)
                        }
                    }
                    ItemFields(d: d, largeType: $largeType)
                    if !related.isEmpty || canEdit {
                        Section("Related items") {
                            ForEach(related, id: \.key) { r in
                                Button { model.show(item: r) } label: { ItemRow(item: r) }
                                    .buttonStyle(.plain)
                                    .contextMenu { if canEdit { unrelate(r) } }
                                    .swipeActions { if canEdit { unrelate(r) } }
                            }
                            if canEdit {
                                Button { relating = true } label: { Label("Add related item", systemImage: "plus") }
                                    .sheet(isPresented: $relating) { RelatedPicker(ref: ref, related: related) }
                            }
                        }
                    }
                    if !d.files.isEmpty || canEdit {
                        Section("Attachments") {
                            ForEach(d.files, id: \.id) { f in
                                Button { download(f) } label: {
                                    HStack {
                                        Label(f.name, systemImage: "paperclip").foregroundStyle(Palette.fg)
                                        Spacer()
                                        if working.contains(doing(f.id)) {
                                            Waiting()
                                        } else {
                                            Text(ByteCountFormatter.string(fromByteCount: Int64(f.size), countStyle: .file)).foregroundStyle(Palette.muted).font(.caption)
                                        }
                                    }
                                }
                                .buttonStyle(.plain)
                                .disabled(workingHere)
                                .contextMenu {
                                    if canEdit { Button(role: .destructive) { removeFile(f) } label: { Label("Remove", systemImage: "trash") } }
                                }
                                .swipeActions {
                                    if canEdit { Button(role: .destructive) { removeFile(f) } label: { Label("Remove", systemImage: "trash") } }
                                }
                            }
                            if canEdit {
                                Button { attaching = true } label: {
                                    Busy(busy.contains(ref), t("Attaching")) { Label("Add attachment", systemImage: "plus") }
                                }
                                .disabled(busy.contains(ref))
                                .fileImporter(isPresented: $attaching, allowedContentTypes: [.item]) { r in
                                    if case .success(let url) = r { attach(url) }
                                }
                            }
                        }
                    }
                    if let p = passkeys, !p.passkeys.isEmpty || p.unreadable > 0 {
                        Section {
                            ForEach(p.passkeys, id: \.credentialId) { k in
                                HStack(spacing: 12) {
                                    Image(systemName: "person.badge.key").foregroundStyle(Palette.muted)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(verbatim: k.rpId).foregroundStyle(Palette.fg)
                                        let sub = [k.userName, k.created > 0 ? t("Created {date}", ["date": date(k.created)]) : ""].filter { !$0.isEmpty }
                                        if !sub.isEmpty { Text(verbatim: sub.joined(separator: " · ")).font(.caption).foregroundStyle(Palette.muted) }
                                    }
                                    Spacer(minLength: 0)
                                    if working.contains(doing("passkey " + k.credentialId.base64EncodedString())) {
                                        Waiting()
                                    } else if canEdit {
                                        Button(role: .destructive) { removingPasskey = k } label: { Image(systemName: "trash") }
                                            .buttonStyle(.borderless)
                                            .foregroundStyle(Palette.danger)
                                            .disabled(workingHere)
                                            .accessibilityLabel(t("Delete the passkey for {site}", ["site": k.rpId]))
                                            .help(t("Delete the passkey for {site}", ["site": k.rpId]))
                                    }
                                }
                            }
                            if p.unreadable > 0 {
                                Text(t("{n} passkeys couldn't be imported.", n: Int(p.unreadable))).font(.footnote).foregroundStyle(Palette.muted)
                            }
                            if !passkeysWork { Text(passkeyNote).font(.footnote).foregroundStyle(Palette.muted) }
                        } header: {
                            Text("Passkeys")
                        }
                    }
                    if !d.passwordHistory.isEmpty {
                        Section("Password history") {
                            ForEach(Array(d.passwordHistory.enumerated()), id: \.offset) { _, p in
                                FieldRow(label: t("until {date}", ["date": date(p.changed)]), value: p.password, kind: "concealed", largeType: $largeType)
                            }
                        }
                    }
                    if !d.history.isEmpty, !history.isEmpty {
                        Section {
                            ForEach(history, id: \.version) { e in
                                let changes = Text(verbatim: e.changes.map(changeText).joined(separator: ", ")).foregroundStyle(Palette.fg)
                                if e.version == nil {
                                    VStack(alignment: .leading, spacing: 2) {
                                        changes
                                        Text(t("Now · {date}", ["date": date(e.updated)])).font(.caption).foregroundStyle(Palette.muted)
                                    }
                                    .accessibilityElement(children: .combine)
                                } else {
                                    Button { model.openVersion = OpenVersion(ref: ref, at: e.updated) } label: {
                                        HStack {
                                            VStack(alignment: .leading, spacing: 2) {
                                                changes
                                                Text(date(e.updated)).font(.caption).foregroundStyle(Palette.muted)
                                            }
                                            Spacer(minLength: 0)
                                            Image(systemName: "chevron.forward").font(.caption.weight(.semibold)).foregroundStyle(Palette.muted).accessibilityHidden(true)
                                        }
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityHint(t("Open this version"))
                                    .help(t("Open this version"))
                                }
                            }
                        } header: {
                            Text("History")
                        } footer: {
                            Text("Plaintext keeps the last 10 versions.")
                        }
                    }
                    Section {
                        Text(t("Created {created} · Updated {updated}", ["created": date(d.created), "updated": date(d.updated)])).font(.footnote).foregroundStyle(Palette.muted)
                    }
                    .listRowBackground(Color.clear)
                }
                #if os(iOS)
                .listStyle(.insetGrouped)
                #endif
                .scrollContentBackground(.hidden)
                .background(Palette.bg)
                // Another item opened in this pane shows nothing revealed (`FieldRow`).
                .environment(\.revealOwner, ref.id)
                // Nor scrolled down to where the last one was.
                .onChanged(of: ref) { _, _ in proxy.scrollTo(Self.top, anchor: .top) }
                }
            } else {
                Text("This item is no longer here.").foregroundStyle(Palette.muted).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        #if os(macOS)
        // The item's title is in the pane: its header bar has none (UI.md "Keyboard-first").
        .navigationTitle(Text(verbatim: ""))
        #else
        .navigationTitle(data.map { Text(itemTitle: $0.title) } ?? Text(verbatim: ""))
        #endif
        .inlineTitle()
        .toolbar { toolbar }
        .onAppear { shown = ref; load() }
        // The Mac keeps this pane, and its toolbar, for the next item opened (`SplitHome.detail`): rebuilding them took
        // ~120 ms an item. Nothing of the last item stays open.
        .onChanged(of: ref) { _, _ in
            (largeType, sharing, moving, exportFile, attaching, removingPasskey, relating) = (nil, false, false, nil, false, nil, false)
            shown = ref
            load()
        }
        .onChanged(of: model.reloads) { _, _ in load() }
        .onChanged(of: model.editor == nil) { _, _ in load() }
        // Deleted for good from here: the phone pushed this screen, so back to the list.
        .onChanged(of: model.purged) { _, id in if id == ref.id, !split { dismiss() } }
        .sheet(item: Binding(get: { largeType.map { LargeTypeText(text: $0) } }, set: { largeType = $0?.text })) { LargeType(text: $0.text) }
        .sheet(isPresented: $sharing) { ShareItemSheet(ref: ref, title: data?.title ?? "") }
        .sheet(isPresented: $moving) { MoveSheet(ref: ref) }
        .sheet(item: $templating) { TemplateEditor(request: $0) }
        // In the item's place, with the back arrow to it.
        .destination(isPresented: Binding(reading: { model.openVersion?.ref == ref }, set: { if !$0 && model.openVersion?.ref == ref { model.openVersion = nil } })) {
            if let v = model.openVersion, v.ref == ref { VersionView(open: v, canRestore: canEdit) }
        }
        .alert(removingPasskey.map { t("Delete the passkey for {site}?", ["site": $0.rpId]) } ?? "", isPresented: Binding(get: { removingPasskey != nil }, set: { if !$0 { removingPasskey = nil } }), presenting: removingPasskey) { k in
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) { removePasskey(k) }
        } message: { _ in
            Text("You won't be able to sign in to that site with it on any of your devices. This can't be undone.")
        }
        .fileExporter(isPresented: Binding(get: { exportFile != nil }, set: { if !$0 { exportFile = nil } }), document: exportFile, contentType: .data, defaultFilename: exportFile?.name) { r in
            exportFile = nil
            if case .failure(let e) = r, (e as? CocoaError)?.code != .userCancelled { model.show(e) }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            // (⌘E is the Item menu's: here it stayed with the item shown before.)
            if canEdit { Button("Edit") { model.edit(ref) } }
            if canWrite && trashed { Button("Restore") { model.restore(ref) } }
            if canWrite || !trashed {
                Menu {
                    if let s = summary, trashed {
                        if canWrite { Button(role: .destructive) { model.purging = s } label: { Label("Delete for good", systemImage: "trash") } }
                    } else if let s = summary {
                        if canEdit {
                            Button { model.setFlags(ref, favorite: !s.favorite, archived: s.archived) } label: {
                                Label(s.favorite ? t("Remove from Favorites") : t("Add to Favorites"), systemImage: s.favorite ? "star.slash" : "star")
                            }
                        }
                        Button { sharing = true } label: { Label("Share…", systemImage: "square.and.arrow.up") }
                        Button(action: copyLink) { Label("Copy item link", systemImage: "link") }
                        if model.newItemTarget() != nil { Button(action: saveAsTemplate) { Label("Save as template", systemImage: "square.on.square.dashed") } }
                        if canEdit {
                            Button { moving = true } label: { Label("Move to vault…", systemImage: "folder") }
                            Button { model.setFlags(ref, favorite: s.favorite, archived: !s.archived) } label: {
                                Label(s.archived ? t("Unarchive") : t("Archive"), systemImage: "archivebox")
                            }
                            Divider()
                            Button(role: .destructive) {
                                model.delete(ref, title: s.title)
                                // The phone pushed this screen: back to the list, as on the Mac and iPad.
                                if !split { dismiss() }
                            } label: { Label("Delete", systemImage: "trash") }
                        }
                    }
                } label: {
                    // The phone covers the list and its toolbar spinner: show it here instead.
                    if !split && model.flagging.contains(ref.id) { ProgressView().controlSize(.small) } else { Image(systemName: "ellipsis.circle") }
                }
                .accessibilityLabel("More actions")
            }
        }
    }

    /// Its fields, never what's in them, to change and save: in its own vault when it can be, else where new items go.
    private func saveAsTemplate() {
        guard let d = data, let (a, v) = canEdit ? (ref.account, ref.vault) : model.newItemTarget() else { return }
        templating = TemplateRequest(account: a, vault: v, template: templateFromItem(item: d), isNew: true)
    }

    private func copyLink() {
        guard let link = try? itemLink(vault: ref.vault, id: ref.item) else { return }
        Clipboard.copyLink(link)
        model.flash(t("Link copied. It opens this item only for people who already have its vault."), icon: "link", long: true)
    }

    private func unrelate(_ r: ItemSummary) -> some View {
        Button(role: .destructive) { model.setRelated(ref, r, false) } label: { Label("Remove", systemImage: "link.badge.minus") }
            .accessibilityLabel(t("Remove {name} from related items", ["name": r.title.isEmpty ? t("Untitled") : r.title]))
    }

    private func header(_ d: ItemData) -> some View {
        Section {
            HStack(spacing: 14) {
                // A stranger's vault's item is never asked for its icon.
                SiteTile(icons: model.icons, title: d.title, brand: itemBrand(title: d.title, urls: d.urls, kind: d.kind, sections: d.sections), account: ref.account,
                         host: vault?.trusted == true ? siteIconHost(urls: d.urls) : "", size: 56, first: true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(itemTitle: d.title).font(.title2.bold()).foregroundStyle(Palette.fg)
                    Label((vault.map { vaultName($0.name) } ?? "") + " · " + kindName(d.kind), systemImage: kindIcon(d.kind, d.icon))
                        .font(.subheadline)
                        .foregroundStyle(Palette.muted)
                }
            }
            .padding(.vertical, 6)
            .id(Self.top)
        }
        .listRowBackground(Color.clear)
    }
    private static let top = "top"

    private func load() {
        // Made for an item no longer shown here: the one shown loads itself.
        guard shown == ref else { return }
        data = try? model.core.item(account: ref.account, vault: ref.vault, id: ref.item)
        passkeys = try? model.core.itemPasskeys(account: ref.account, vault: ref.vault, id: ref.item)
        related = model.core.relatedItems(account: ref.account, vault: ref.vault, id: ref.item)
        history = (try? model.core.itemHistory(account: ref.account, vault: ref.vault, id: ref.item)) ?? []
    }

    /// Passkeys aren't versioned: once confirmed, it's gone for good on every device.
    private func removePasskey(_ k: PasskeyData) {
        guard !workingHere else { return }
        let token = doing("passkey " + k.credentialId.base64EncodedString())
        working.insert(token)
        let gen = model.lockGen
        Task {
            defer { working.remove(token) }
            do {
                try await model.call { [ref] in try $0.removePasskey(account: ref.account, vault: ref.vault, id: ref.item, credentialId: k.credentialId) }
                guard gen == model.lockGen else { return } // locked meanwhile
                // Also takes it out of the system's AutoFill suggestions.
                model.reload()
                load()
                model.flash(t("Passkey deleted"), icon: "trash")
            } catch { model.show(error) }
        }
    }

    private func attach(_ url: URL) {
        let ok = url.startAccessingSecurityScopedResource()
        // The server takes files up to 64 MiB, sealed.
        guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, UInt64(size) <= maxAttachment() else {
            if ok { url.stopAccessingSecurityScopedResource() }
            model.banner = t("Attachments can be up to 64 MB.")
            return
        }
        let name = url.lastPathComponent
        busy.insert(ref)
        Task {
            defer {
                if ok { url.stopAccessingSecurityScopedResource() }
                busy.remove(ref)
            }
            do {
                try await model.call { [ref] in try $0.attachFile(account: ref.account, vault: ref.vault, id: ref.item, name: name, data: try Data(contentsOf: url)) }
                model.reload()
                load()
                model.flash(t("Attached {name}", ["name": name]))
            } catch { model.show(error) }
        }
    }

    private func removeFile(_ f: FileData) {
        guard !workingHere else { return }
        let token = doing(f.id)
        working.insert(token)
        Task {
            defer { working.remove(token) }
            do {
                try await model.call { [ref] in try $0.removeFile(account: ref.account, vault: ref.vault, id: ref.item, file: f.id) }
                model.reload()
                load()
                model.flash(t("Removed {name}", ["name": f.name]), icon: "trash")
            } catch { model.show(error) }
        }
    }

    private func download(_ f: FileData) {
        guard !workingHere else { return }
        let token = doing(f.id)
        working.insert(token)
        Task {
            defer { working.remove(token) }
            do {
                let bytes = try await model.call { [ref] in try $0.downloadFile(account: ref.account, vault: ref.vault, id: ref.item, file: f.id) }
                // Not over another item opened meanwhile.
                if shown == ref { exportFile = ExportFile(name: f.name, data: bytes) }
            } catch { model.show(error) }
        }
    }
}

/// An item's fields as its page shows them, from the login's to its tags: the item's own or an earlier version's.
struct ItemFields: View {
    @EnvironmentObject var model: AppModel
    let d: ItemData
    @Binding var largeType: String?

    var body: some View {
        Section {
            if !d.username.isEmpty { FieldRow(label: t("username"), value: d.username, kind: "text", largeType: $largeType) }
            if !d.password.isEmpty { FieldRow(label: t("password"), value: d.password, kind: "concealed", largeType: $largeType) }
            if !d.totp.isEmpty { TotpRow(spec: d.totp) }
            ForEach(Array(d.urls.enumerated()), id: \.offset) { i, u in
                FieldRow(label: i == 0 ? t("website") : t("website {number}", ["number": i + 1]), value: u, kind: "url", largeType: $largeType)
            }
        }
        ForEach(Array(shownSections(kind: d.kind, sections: d.sections).enumerated()), id: \.offset) { _, s in
            let fields = s.fields.filter { !$0.value.isEmpty }
            if !fields.isEmpty {
                Section(t(s.title)) {
                    ForEach(Array(fields.enumerated()), id: \.offset) { _, f in
                        if f.kind == "otp" {
                            TotpRow(spec: f.value, label: f.label.isEmpty ? t("one-time code") : t(f.label))
                        } else {
                            FieldRow(label: t(f.label), value: dateShown(kind: f.kind, value: f.value, sample: dateSample()), kind: f.kind, largeType: $largeType)
                        }
                    }
                }
            }
        }
        if let code = wifiCode(item: d) { Section { WifiCodeRow(code: code) } }
        SSHKeyRows(d: d, largeType: $largeType)
        if !d.notes.isEmpty && d.concealNotes {
            Section { FieldRow(label: t("notes"), value: d.notes, kind: "concealed", largeType: $largeType, prose: true) }
        } else if !d.notes.isEmpty {
            Section("Notes") {
                HStack(alignment: .top, spacing: 12) {
                    NotesText(notes: d.notes)
                    Spacer(minLength: 0)
                    Button { model.copyValue(d.notes, what: t("Notes")) } label: { Image(systemName: "doc.on.doc") }
                        .buttonStyle(.borderless)
                        .foregroundStyle(Palette.accent)
                        .accessibilityLabel(t("Copy {label}", ["label": lower(t("Notes"))]))
                }
            }
        }
        if !d.tags.isEmpty {
            Section("Tags") {
                Text(d.tags.map { "#\($0)" }.joined(separator: "  ")).foregroundStyle(Palette.accent)
            }
        }
    }
}

/// Notes with their Markdown shown, as the core reads it (`notesBlocks`, DESIGN "Notes"): only styled text, since anyone
/// who can write to the vault wrote them. A link's address is always in the text.
struct NotesText: View {
    let notes: String
    /// Not hidden notes once revealed: what the system copies from a selection isn't cleared from the clipboard.
    var selectable = true

    var body: some View {
        let blocks = notesBlocks(notes: notes)
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { i, b in
                block(b).padding(.top, i == 0 ? 0 : b.kind == .heading ? 14 : b.kind == .item && blocks[i - 1].kind == .item ? 3 : 8)
            }
        }
        .foregroundStyle(Palette.fg)
        .tint(Palette.accent)
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func block(_ b: NoteBlock) -> some View {
        switch b.kind {
        case .text: text(b)
        case .heading: text(b).accessibilityAddTraits(.isHeader)
        case .item:
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(verbatim: b.marker).foregroundStyle(Palette.muted)
                text(b)
            }
            .padding(.leading, CGFloat(b.level) * 18)
        case .code:
            text(b)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Palette.code, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
    }

    @ViewBuilder
    private func text(_ b: NoteBlock) -> some View {
        if selectable {
            #if os(iOS)
            SelectableNote(block: b)
            #else
            NoteText(block: b).textSelection(.enabled)
            #endif
        } else {
            NoteText(block: b)
        }
    }
}

#if os(iOS)
/// A block's text to select, with links to press. A text view: in SwiftUI's own text a link doesn't open once the text,
/// or any beside it in the row, can be selected.
private struct SelectableNote: UIViewRepresentable {
    let block: NoteBlock
    @Environment(\.dynamicTypeSize) private var size // read, so the fonts follow it

    /// No preview on a long press: that fetches the page.
    final class Links: NSObject, UITextViewDelegate {
        @available(iOS 17.0, *)
        func textView(_ v: UITextView, menuConfigurationFor item: UITextItem, defaultMenu: UIMenu) -> UITextItem.MenuConfiguration? {
            UITextItem.MenuConfiguration(preview: nil, menu: defaultMenu)
        }

        func textView(_ v: UITextView, shouldInteractWith url: URL, in range: NSRange, interaction: UITextItemInteraction) -> Bool {
            interaction == .invokeDefaultAction
        }
    }

    func makeCoordinator() -> Links { Links() }

    func makeUIView(context: Context) -> UITextView {
        let v = UITextView()
        v.delegate = context.coordinator
        v.isEditable = false
        v.isScrollEnabled = false
        v.backgroundColor = .clear
        v.textContainerInset = .zero
        v.textContainer.lineFragmentPadding = 0
        v.linkTextAttributes = [.foregroundColor: UIColor(Palette.accent)]
        return v
    }

    func updateUIView(_ v: UITextView, context: Context) {
        _ = size
        let text = styled()
        if v.attributedText != text { v.attributedText = text }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView v: UITextView, context: Context) -> CGSize? {
        let fit = v.sizeThatFits(CGSize(width: proposal.width ?? .greatestFiniteMagnitude, height: .greatestFiniteMagnitude))
        return CGSize(width: min(fit.width, proposal.width ?? fit.width), height: fit.height)
    }

    private func styled() -> NSAttributedString {
        let base = UIFont.preferredFont(forTextStyle: block.kind == .code ? .callout : block.kind == .heading ? (block.level == 1 ? .title3 : .headline) : .body)
        return block.spans.reduce(into: NSMutableAttributedString()) { all, s in
            var font = block.kind == .code || s.code ? UIFont.monospacedSystemFont(ofSize: base.pointSize, weight: .regular) : base
            var traits = font.fontDescriptor.symbolicTraits
            if s.bold || block.kind == .heading { traits.insert(.traitBold) }
            if s.italic { traits.insert(.traitItalic) }
            if let d = font.fontDescriptor.withSymbolicTraits(traits) { font = UIFont(descriptor: d, size: 0) }
            var a: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: UIColor(Palette.fg)]
            if s.code { a[.backgroundColor] = UIColor(Palette.code) }
            if let l = s.link.flatMap(URL.init(string:)) { a[.link] = l }
            all.append(NSAttributedString(string: s.text, attributes: a))
        }
    }
}
#endif

private struct NoteText: View {
    let block: NoteBlock

    var body: some View {
        Text(styled).font(font)
    }

    private var font: Font {
        switch block.kind {
        case .heading: return block.level == 1 ? .title3.bold() : .headline
        case .code: return .callout.monospaced()
        default: return .body
        }
    }

    private var styled: AttributedString {
        block.spans.reduce(into: AttributedString()) { all, s in
            var a = AttributedString(s.text)
            var style: InlinePresentationIntent = []
            if s.bold { style.insert(.stronglyEmphasized) }
            if s.italic { style.insert(.emphasized) }
            if s.code { style.insert(.code) }
            if !style.isEmpty { a.inlinePresentationIntent = style }
            if s.code { a.backgroundColor = Palette.code }
            if let l = s.link { a.link = URL(string: l) }
            all.append(a)
        }
    }
}

/// A Wi-Fi item's code for a phone's camera (DESIGN "Wi-Fi codes"): it holds the password, so it's drawn only on a tap,
/// as a password shows, and for the item it was tapped on (`FieldRow`).
struct WifiCodeRow: View {
    let code: WifiCode
    @State private var shownFor: String?
    @Environment(\.revealOwner) private var owner
    private var shown: Bool { shownFor == owner }

    var body: some View {
        Group {
            switch code {
            case .enterprise:
                Text("Networks that sign each person in (WPA Enterprise) can't be joined with a QR code.").font(.subheadline).foregroundStyle(Palette.muted)
            case .code(let text):
                VStack(alignment: .leading, spacing: 12) {
                    Button { shownFor = shown ? nil : owner } label: { Label(shown ? t("Hide QR code") : t("Show QR code"), systemImage: "qrcode") }
                        .buttonStyle(.borderless)
                        .foregroundStyle(Palette.accent)
                        .frame(minHeight: 32)
                    if shown {
                        QRImage(text: text).frame(maxWidth: 240).accessibilityLabel("Wi-Fi QR code")
                        Text("Scan it with a phone's camera to join the network. Anyone who can see it can join too.").font(.subheadline).foregroundStyle(Palette.muted)
                    }
                }
            }
        }
        .listRowBackground(Palette.surface)
        // Back on that item later, it's hidden again.
        .onChanged(of: owner) { _, _ in shownFor = nil }
    }
}

/// An earlier version, read-only in the item's place and laid out like it, with *Restore…*, which asks first
/// (UI.md "Item detail" → History). Copying, the shortcuts too, copies from it.
struct VersionView: View {
    @EnvironmentObject var model: AppModel
    let open: OpenVersion
    let canRestore: Bool
    @State private var data: ItemData?
    @State private var largeType: String?
    @State private var asking = false
    private var busy: Bool { model.restoring.contains(open.ref.id) }

    var body: some View {
        Group {
            if let v = data {
                List {
                    Section {
                        HStack(spacing: 14) {
                            Monogram(title: v.title, size: 56)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(itemTitle: v.title).font(.title2.bold()).foregroundStyle(Palette.fg)
                                Text(t("Version from {date}", ["date": date(open.at)])).font(.subheadline).foregroundStyle(Palette.muted)
                            }
                        }
                        .padding(.vertical, 6)
                    }
                    .listRowBackground(Color.clear)
                    ItemFields(d: v, largeType: $largeType)
                }
                #if os(iOS)
                .listStyle(.insetGrouped)
                #endif
                .scrollContentBackground(.hidden)
                .background(Palette.bg)
            } else {
                Text("This version can't be read.").foregroundStyle(Palette.muted).frame(maxWidth: .infinity, maxHeight: .infinity).background(Palette.bg)
            }
        }
        .navigationTitle(data.map { Text(itemTitle: $0.title) } ?? Text("History"))
        .inlineTitle()
        .toolbar {
            if canRestore && data != nil {
                ToolbarItem(placement: .primaryAction) {
                    if busy { Waiting() } else { Button("Restore…") { asking = true } }
                }
            }
        }
        #if os(macOS)
        // Escape goes back to the item.
        .onExitCommand { if model.openVersion == open { model.openVersion = nil } }
        #endif
        .onAppear(perform: load)
        // A sync meanwhile: found again by when it was saved.
        .onChanged(of: model.reloads) { _, _ in load() }
        .sheet(item: Binding(get: { largeType.map { LargeTypeText(text: $0) } }, set: { largeType = $0?.text })) { LargeType(text: $0.text) }
        .alert(t("Restore the version from {date}", ["date": date(open.at)]), isPresented: $asking) {
            Button("Cancel", role: .cancel) {}
            Button("Restore", action: restore)
        } message: {
            Text("The item goes back to how it was then. What it is now stays in its history.")
        }
    }

    private func load() {
        data = model.version(open)
    }

    private func restore() {
        guard model.restoring.insert(open.ref.id).inserted else { return }
        let gen = model.lockGen
        Task { [model, open] in
            defer { model.restoring.remove(open.ref.id) }
            do {
                // Found by when it was saved under the lock that restores it: a sync meanwhile may have moved it.
                try await model.call { try $0.restoreVersionAt(account: open.ref.account, vault: open.ref.vault, id: open.ref.item, updated: open.at) }
                guard gen == model.lockGen else { return }
                model.reload()
                if model.openVersion == open { model.openVersion = nil }
                model.flash(t("Version restored"))
            } catch PlaintextError.NotFound {
                // Dropped by the cap meanwhile.
                guard gen == model.lockGen else { return }
                model.banner = t("This version can't be read.")
            } catch { model.show(error) }
        }
    }
}

/// One line of an item's History in the app's language (ffi `historyChange`, so every app words it the same);
/// `{what}` is a field's label, a built-in one translated. A line it doesn't know (a newer core's) shows as written.
func changeText(_ line: String) -> String {
    guard let c = historyChange(line: line) else { return line }
    guard let name = c.name else { return t(c.template) }
    switch name {
    case "n": return t(c.template, n: Int(c.value ?? "") ?? 0)
    case "what": return t(c.template, ["what": t(c.value ?? "")])
    default: return t(c.template, [name: c.value ?? ""])
    }
}

func date(_ ms: UInt64) -> String {
    guard ms > 0 else { return "—" }
    return Date(timeIntervalSince1970: Double(ms) / 1000).formatted(date: .abbreviated, time: .shortened)
}

/// How the system's region writes 22 November 2033 as a short date, which tells the core the format of its dates
/// (`dateShown`, `dateTyped`). With another language chosen for the app the current locale is that language's, so then it's
/// the system's own.
func dateSample() -> String {
    let system = UserDefaults.standard.string(forKey: "AppleLocale").map { Locale(identifier: $0) }
    return dateSample(system.flatMap { $0.language.languageCode == Locale.current.language.languageCode ? nil : $0 } ?? .current)
}

func dateSample(_ region: Locale) -> String {
    let f = DateFormatter()
    f.locale = region
    // Dates are kept by the Gregorian calendar, whatever other one the region writes.
    f.calendar = Calendar(identifier: .gregorian)
    f.dateStyle = .short
    f.timeStyle = .none
    return f.string(from: DateComponents(calendar: f.calendar, timeZone: f.timeZone, year: 2033, month: 11, day: 22, hour: 12).date ?? Date())
}

func date(seconds: UInt64) -> String {
    Date(timeIntervalSince1970: Double(seconds)).formatted(date: .abbreviated, time: .shortened)
}

struct ExportFile: FileDocument {
    static var readableContentTypes: [UTType] { [.data] }
    static var writableContentTypes: [UTType] { [.data, .pdf, .json] }
    var name: String
    var data: Data
    /// Readable by this user only, as `ssh` asks of a private key.
    var ownerOnly = false
    init(name: String, data: Data, ownerOnly: Bool = false) { (self.name, self.data, self.ownerOnly) = (name, data, ownerOnly) }
    init(configuration: ReadConfiguration) throws { (name, data) = ("", configuration.file.regularFileContents ?? Data()) }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        let w = FileWrapper(regularFileWithContents: data)
        if ownerOnly { w.fileAttributes[FileAttributeKey.posixPermissions.rawValue] = 0o600 }
        return w
    }
}

private struct LargeTypeText: Identifiable {
    var text: String
    var id: String { text }
}

extension EnvironmentValues {
    /// The item whose fields are shown (`FieldRow`).
    @Entry var revealOwner = ""
}

/// Label above value. Concealed values show dots with reveal, copy and Large type.
struct FieldRow: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openURL) private var openURL
    let label: String
    let value: String
    let kind: String
    @Binding var largeType: String?
    /// Hidden notes: text that can be long and span lines, so no monospace and no large type.
    var prose = false
    /// Revealed for the value it was revealed on, and the item (`revealOwner`): rows go by their place, so an edit can put
    /// another field here, and the Mac's item pane keeps its rows for the next item.
    @State private var revealedFor: [String]?
    @Environment(\.revealOwner) private var owner
    private var revealed: Bool { revealedFor == [owner, value] }

    private var secret: Bool { hiddenKind(kind: kind) }
    private var map: URL? { kind == "location" ? locationLink(value: value, maps: "apple").flatMap { URL(string: $0) } : nil }
    private var mono: Bool { !prose && secret }
    /// Isolated (FSI…PDI), so a value with no letters at its edges, like the password `123!`, keeps its order in
    /// Arabic (UI.md "Right-to-left"); a value in Arabic still reads right to left. Copy takes `value` itself.
    private var shown: String { "\u{2068}\(value)\u{2069}" }

    var body: some View {
        HStack(alignment: prose && revealed ? .top : .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(label).font(.caption).foregroundStyle(Palette.muted)
                Group {
                    if secret && !revealed {
                        Text(String(repeating: "•", count: min(max(value.count, 8), 16))).accessibilityLabel("Hidden")
                    } else if prose {
                        NotesText(notes: value, selectable: false)
                    } else if kind == "url" {
                        Text(shown).foregroundStyle(Palette.accent).accessibilityLabel(Text(verbatim: value))
                    } else if let map {
                        // Says who gets the place before it goes there.
                        VStack(alignment: .leading, spacing: 6) {
                            Text(shown).accessibilityLabel(Text(verbatim: value))
                            Button { openURL(map) } label: { Label("Open in Apple Maps", systemImage: "map").font(.callout) }
                        }
                    } else {
                        Text(shown).accessibilityLabel(Text(verbatim: value))
                    }
                }
                .font(mono ? .body.monospaced() : .body)
                .foregroundStyle(Palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            if secret {
                Button { revealedFor = revealed ? nil : [owner, value] } label: { Image(systemName: revealed ? "eye.slash" : "eye") }
                    .accessibilityLabel(revealed ? t("Hide {label}", ["label": lower(label)]) : t("Reveal {label}", ["label": lower(label)]))
            }
            if secret && !prose {
                Button { largeType = value } label: { Image(systemName: "textformat.size") }
                    .accessibilityLabel(t("Show {label} in large type", ["label": lower(label)]))
            }
            Button { model.copyValue(value, what: label.prefix(1).uppercased() + label.dropFirst()) } label: { Image(systemName: "doc.on.doc") }
                .accessibilityLabel(t("Copy {label}", ["label": lower(label)]))
        }
        .buttonStyle(.borderless)
        .foregroundStyle(Palette.accent)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .onTapGesture {
            // Revealed notes may have links to tap; the button copies them.
            if prose && revealed { return }
            if kind == "url", let u = webURL(value) { openURL(u) } else { model.copyValue(value, what: label.prefix(1).uppercased() + label.dropFirst(), leave: false) }
        }
        .listRowBackground(Palette.surface)
        // Back on that item later, it's hidden again.
        .onChanged(of: [owner, value]) { _, _ in revealedFor = nil }
    }
}

/// The current code with a countdown ring; the next code in the last 5 seconds.
struct TotpRow: View {
    @EnvironmentObject var model: AppModel
    let spec: String
    var label = t("one-time code")
    private var what: String { label.prefix(1).uppercased() + label.dropFirst() }

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            if let c = totpCode(spec: spec) {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(label).font(.caption).foregroundStyle(Palette.muted)
                        Text(grouped(c.code)).font(.title3.monospaced().weight(.semibold)).foregroundStyle(Palette.fg)
                        if c.remaining <= 5 {
                            Text(t("Next: {code}", ["code": grouped(c.next)])).font(.caption.monospaced()).foregroundStyle(Palette.muted)
                        }
                    }
                    Spacer()
                    ZStack {
                        Circle().stroke(Palette.line, lineWidth: 3)
                        Circle()
                            .trim(from: 0, to: CGFloat(c.remaining) / CGFloat(max(c.period, 1)))
                            .stroke(c.remaining <= 5 ? Palette.warn : Palette.accent, style: StrokeStyle(lineWidth: 3, lineCap: .round))
                            .rotationEffect(.degrees(-90))
                            .animation(.linear(duration: 1), value: c.remaining)
                        Text(String(c.remaining)).font(.caption2.monospacedDigit()).foregroundStyle(Palette.muted)
                    }
                    .frame(width: 30, height: 30)
                    .accessibilityLabel(t("{n} seconds left", n: Int(c.remaining)))
                    Button { model.copyValue(c.code, what: what) } label: { Image(systemName: "doc.on.doc") }
                        .buttonStyle(.borderless)
                        .foregroundStyle(Palette.accent)
                        .accessibilityLabel(t("Copy {label}", ["label": lower(label)]))
                }
                .frame(minHeight: 52)
                .contentShape(Rectangle())
                .onTapGesture { model.copyValue(c.code, what: what, leave: false) }
            } else {
                FieldRow(label: label, value: t("That one-time code setup isn't valid."), kind: "text", largeType: .constant(nil))
            }
        }
        .listRowBackground(Palette.surface)
    }

    private func grouped(_ s: String) -> String {
        s.count == 6 ? "\(s.prefix(3)) \(s.suffix(3))" : s
    }
}

/// One character per box, alternating tint, digits and symbols colored.
struct LargeType: View {
    let text: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 54), spacing: 6)], spacing: 6) {
                    ForEach(Array(text.enumerated()), id: \.offset) { i, ch in
                        VStack(spacing: 2) {
                            Text(String(ch))
                                .font(.system(size: 34, weight: .medium, design: .monospaced))
                                .foregroundStyle(ch.isNumber ? Palette.accent : (ch.isLetter ? Palette.fg : Palette.warn))
                            Text(String(i + 1)).font(.caption2).foregroundStyle(Palette.muted)
                        }
                        .frame(maxWidth: .infinity, minHeight: 72)
                        .background(i % 2 == 0 ? Palette.surface : Palette.code, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .accessibilityLabel(String(i + 1) + ": " + String(ch))
                    }
                }
                .padding(16)
            }
            .background(Palette.bg)
            .navigationTitle("Large type")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        #if os(macOS)
        .frame(minWidth: 520, minHeight: 320)
        #endif
    }
}

/// Pick another item of the same vault to show on this one's page (UI.md "Item detail" → Related items).
struct RelatedPicker: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let ref: ItemRef
    let related: [ItemSummary]
    @State private var query = ""

    var body: some View {
        let taken = Set(related.map(\.id) + [ref.item])
        let items = model.core.items(account: ref.account, vault: ref.vault, query: query, archived: false).filter { !taken.contains($0.id) }
        NavigationStack {
            List {
                Section {
                    TextField("Search", text: $query).plainInput()
                } footer: {
                    Text("Pick an item in the same vault. Each will show the other on its page.")
                }
                if items.isEmpty {
                    Text(query.isEmpty ? t("This vault has no other items to add.") : t("No matches")).foregroundStyle(Palette.muted)
                }
                ForEach(items, id: \.key) { i in
                    Button {
                        model.setRelated(ref, i, true)
                        dismiss()
                    } label: { ItemRow(item: i) }
                        .buttonStyle(.plain)
                }
            }
            .navigationTitle("Add related item")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        #if os(macOS)
        .frame(width: 420, height: 480)
        #endif
    }
}

/// *Move to vault…*: one item moves here, with a toast; for several, the vault picked goes to `onPick`, whose move
/// shows its own progress once this sheet has closed (`moveMany`).
struct MoveSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let refs: [ItemRef]
    var onPick: ((VaultInfo) -> Void)?
    @State private var busy = false
    @State private var error: String?

    init(ref: ItemRef) { refs = [ref] }
    init(refs: [ItemRef], onPick: @escaping (VaultInfo) -> Void) {
        self.refs = refs
        self.onPick = onPick
    }

    var body: some View {
        NavigationStack {
            List {
                // Here, not on the banner, which this sheet covers.
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
                ForEach(model.accounts, id: \.id) { a in
                    Section(model.accounts.count > 1 ? "\(a.username)@\(a.server.components(separatedBy: "://").last ?? "")" : "") {
                        ForEach(model.vaults.filter { $0.accountId == a.id && model.canTake($0, refs) }, id: \.key) { v in
                            Button { pick(v) } label: { Label(vaultName(v.name), systemImage: "folder").foregroundStyle(Palette.fg) }
                        }
                    }
                }
            }
            .disabled(busy)
            .overlay { if busy { Pending() } }
            .navigationTitle("Move to vault")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) } }
        }
        // Not mid-move: its outcome needs this sheet to show in.
        .staysOpen(busy)
        #if os(macOS)
        .frame(width: 400, height: 420)
        #endif
    }

    private func pick(_ v: VaultInfo) {
        if let onPick {
            onPick(v)
            dismiss()
            return
        }
        guard let ref = refs.first else { return }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await model.moveOne(ref, to: v)
                dismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// *Move to vault…* for several items: once the vault is picked and the sheet is gone, the move starts and its own
/// sheet shows its progress (one sheet at a time).
struct MoveMany: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var isPresented: Bool
    let refs: [ItemRef]
    @State private var picked: (refs: [ItemRef], vault: VaultInfo)?

    func body(content: Content) -> some View {
        content.sheet(isPresented: $isPresented, onDismiss: {
            if let p = picked { picked = nil; model.moveMany(p.refs, to: p.vault) }
        }) {
            MoveSheet(refs: refs) { picked = (refs, $0) }
        }
    }
}

/// A move of many items on its way (UI.md "Selecting many"): its step, then how it went. *Close* leaves it running.
struct MovingSheet: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject var m: Moving

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text(m.result ?? step).foregroundStyle(Palette.fg).frame(maxWidth: .infinity, alignment: .leading)
                    if m.result != nil {
                        ProgressView(value: 1)
                    } else if case .files(let done, let total) = m.step {
                        ProgressView(value: Double(done), total: Double(max(total, 1)))
                    } else {
                        ProgressView().frame(maxWidth: .infinity)
                    }
                    ForEach(m.failures, id: \.self) { Text($0).font(.callout).foregroundStyle(Palette.muted) }
                }
                .padding(20)
            }
            .background(Palette.bg)
            .navigationTitle("Move to vault")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button(t("Close")) { model.closeMoving() } } }
        }
        #if os(macOS)
        .frame(width: 420, height: 260)
        #endif
    }

    private var step: String {
        switch m.step {
        case .checking: return t("Checking {n} items…", n: m.count)
        case .files(let done, let total): return t("Re-encrypting attachments for {name} ({done} of {total})…", ["name": m.name, "done": Int(done) + 1, "total": Int(total)])
        case .copying: return t("Copying {n} items to {name}…", n: m.count, ["name": m.name])
        case .removing: return t("Removing them from where they were…")
        }
    }
}
