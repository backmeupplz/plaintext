import AuthenticationServices
import Combine
import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
import Carbon.HIToolbox
#endif

// Import as the Linux, Windows and Android apps have it (UI.md "Import on Linux, Windows, Android, the Mac, iPhone, iPad
// and in the web app"): the file is read first and shown with where each of its vaults goes, then one bar while it imports,
// which asks before it stops.

/// An import's latest step, set on the import's thread for the screen to show, and whether to stop it. It never
/// calls back into the core (which waits for the import) and never throws.
final class ImportWatch: ImportListener, @unchecked Sendable {
    private let lock = NSLock()
    private var latest: ImportStep?
    private var stopping = false
    var step: ImportStep? { lock.withLock { latest } }
    /// Stop after the item it's on; what it saved still syncs.
    func stop() { lock.withLock { stopping = true } }
    func progress(step: ImportStep) -> Bool { lock.withLock { latest = step; return !stopping } }
}

/// Where a part of the file goes: a vault we have, one the import makes, or the default vault when this device can't name it.
enum ImportTo { case have, new, defaultVault }

/// Where an import puts things, for its last step.
struct ImportDestination: Equatable {
    var name: String
    var items: Int
    var attachments: Int
    var bytes: Int64
    var to: ImportTo
}

/// Bigger isn't an export (the other apps' limit too).
let importMax = 1 << 30

/// A source vault that gets a vault of its own name: not "Personal" or unnamed ones, which go to the default vault.
func namedPart(_ p: ImportPart) -> Bool { !p.name.isEmpty && !sameName(p.name, "personal") }

/// The same name but for ASCII case, as the import matches vault names (so "Ärzte" and "ärzte" are two).
func sameName(_ a: String, _ b: String) -> Bool {
    let (x, y) = (Array(a.unicodeScalars), Array(b.unicodeScalars))
    return x.count == y.count && zip(x, y).allSatisfy { p, q in p == q || p.isASCII && p.properties.isAlphabetic && p.value | 0x20 == q.value | 0x20 }
}

/// "1,252" in the app's language.
func grouped(_ n: Int) -> String { n.formatted(.number.locale(Locale(identifier: appLanguage))) }

/// A byte count as the system words it ("24 MB").
func fileSize(_ b: Int64) -> String { ByteCountFormatter.string(fromByteCount: b, countStyle: .file) }

/// "300 items, 4 attachments (24 MB)".
func importCounts(_ items: Int, _ attachments: Int, _ bytes: Int64) -> String {
    let i = t("{n} items", n: items)
    return attachments == 0 ? i : t("{items}, {n} attachments ({size})", n: attachments, ["items": i, "size": fileSize(bytes)])
}

/// The vaults an import into vaults of the same names makes, each once (as the import does).
func newVaults(_ parts: [ImportPart]) -> [String] {
    var names: [String] = []
    for p in parts where p.vault == nil && namedPart(p) && !names.contains(where: { sameName($0, p.name) }) { names.append(p.name) }
    return names
}

/// "Work", "Work and Family", "Work, Family and Shared".
func andList(_ names: [String]) -> String {
    names.count < 2 ? names.first ?? "" : t("{names} and {last}", ["names": names.dropLast().joined(separator: ", "), "last": names.last!])
}

/// The Import button's words: what pressing it does.
func importButton(_ newVaults: Int, into: String?) -> String {
    if let into { return t("Import into {name}", ["name": into]) }
    return newVaults == 0 ? t("Import") : t("Create {n} vaults and import", n: newVaults)
}

/// A part's line: its counts and where it goes.
func importGoes(_ p: ImportPart, name: String, to: ImportTo) -> String {
    let counts = importCounts(Int(p.items), Int(p.attachments), Int64(p.bytes))
    switch to {
    case .new: return t("{counts} → new vault {name}", ["counts": counts, "name": name])
    case .defaultVault: return t("{counts} → your default vault", ["counts": counts])
    case .have: return t("{counts} → your vault {name}", ["counts": counts, "name": name])
    }
}

/// The parts gathered by where they go, as the end lists them.
func gather(_ parts: [ImportPart], _ dest: (ImportPart) -> (String, ImportTo)) -> [ImportDestination] {
    var out: [ImportDestination] = []
    for p in parts {
        let (name, to) = dest(p)
        if let i = out.firstIndex(where: { $0.to == to && sameName($0.name, name) }) {
            out[i].items += Int(p.items)
            out[i].attachments += Int(p.attachments)
            out[i].bytes += Int64(p.bytes)
        } else {
            out.append(ImportDestination(name: name, items: Int(p.items), attachments: Int(p.attachments), bytes: Int64(p.bytes), to: to))
        }
    }
    return out
}

/// How far an import is, 0 to 1. Each stage with anything to do gets a share of the bar (the uploads and the pushes,
/// the slow parts, the most), filled as its count goes. `vaults`, `attachments`: whether it makes any, has any.
func importFraction(_ s: ImportStep, vaults: Bool, attachments: Bool) -> Double {
    let weights: [Double] = [vaults ? 1 : 0, 1, attachments ? 6 : 0, 3]
    let i: Int
    switch s.stage {
    case .vaults: i = 0
    case .items: i = 1
    case .attachments: i = 2
    case .sync: i = 3
    }
    let part: Double = s.stage == .attachments && s.bytesTotal > 0 ? Double(s.bytes) / Double(s.bytesTotal)
        : s.total == 0 ? 1 : Double(s.done) / Double(s.total)
    return (weights[..<i].reduce(0, +) + weights[i] * min(part, 1)) / weights.reduce(0, +)
}

/// "Saving items 412 of 1,252", "Uploading attachments 3 of 17 (24 MB of 130 MB)", "Syncing Work…".
func importStatus(_ s: ImportStep) -> String {
    switch s.stage {
    case .vaults: return t("Making vaults…")
    case .items: return t("Saving items {done} of {total}", ["done": grouped(Int(s.done)), "total": grouped(Int(s.total))])
    case .attachments:
        return t("Uploading attachments {done} of {total} ({size} of {total_size})", [
            "done": grouped(Int(s.done)), "total": grouped(Int(s.total)), "size": fileSize(Int64(s.bytes)), "total_size": fileSize(Int64(s.bytesTotal)),
        ])
    case .sync: return s.vault.isEmpty ? t("Syncing…") : t("Syncing {name}…", ["name": vaultName(s.vault)])
    }
}

/// What a stopped import says: what it made, and whether importing the file again is safe.
func importStopped(_ items: Int, made: [String]) -> String {
    var text = [items == 0 ? t("Nothing was imported.") : t("They're in your vaults.")]
    if made.count == 1 { text.append(t("It made the vault {name}.", ["name": made[0]])) }
    if made.count > 1 { text.append(t("It made the vaults {names}.", ["names": andList(made)])) }
    text.append(items == 0 ? t("You can import this file again.")
        : t("Importing this file again would add them twice: add what's missing by hand, or delete what was imported and import it again."))
    return text.joined(separator: " ")
}

/// A sentence to show in place of a file that can't be imported.
private struct ImportFileError: LocalizedError {
    let errorDescription: String?
}

/// The file to import, whole; what to say instead when it can't be read or is too big to be an export. Blocking.
func readImport(_ url: URL) throws -> Data {
    let ok = url.startAccessingSecurityScopedResource()
    defer { if ok { url.stopAccessingSecurityScopedResource() } }
    if let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size > importMax {
        throw ImportFileError(errorDescription: t("That file is over 1 GB, too big to be an export. Check that you picked the right one."))
    }
    guard let data = try? Data(contentsOf: url) else {
        throw ImportFileError(errorDescription: t("Couldn’t read that file. Check that you can open it, then try again."))
    }
    if data.count > importMax {
        throw ImportFileError(errorDescription: t("That file is over 1 GB, too big to be an export. Check that you picked the right one."))
    }
    return data
}

/// Overwrites the file's bytes once they're no longer needed: its passwords are in them.
func wipe(_ data: inout Data) { data.resetBytes(in: 0..<data.count) }

/// A file's bytes on their way to the core, held in one place so they can be wiped there (a copy of a `Data` that's
/// still shared would be wiped instead).
final class ImportBytes: @unchecked Sendable {
    var data = Data()
    func wipe() { Plaintext.wipe(&data) }
}

/// What's in the picked file, before anything is written: its parts, and where Into starts.
struct ImportPreview {
    let account: String
    let format: ImportFormat
    let url: URL
    let parts: [ImportPart]
    /// The vault in view, when it takes items.
    let start: String?
    /// The vault in view's name, when it can only be viewed.
    let viewOnly: String?
}

/// An import on its way: what the screen needs to show it, and its outcome once it's done.
@MainActor
final class ImportRun: ObservableObject {
    let objectWillChange = ObservableObjectPublisher()
    let format: ImportFormat
    let outs: [ImportDestination]
    let makes: Bool
    let attachments: Bool
    let watch = ImportWatch()
    @Tracked var stopping = false
    @Tracked var result: ImportResult? = nil
    /// What to say instead of a result: the file couldn't be read again, or the import failed.
    @Tracked var failed: String? = nil
    /// Import sheets showing it: with none, its end shows as a toast and on the banner.
    @Tracked var shown = 0
    var finished: Bool { result != nil || failed != nil }

    init(format: ImportFormat, outs: [ImportDestination], makes: Bool, attachments: Bool) {
        (self.format, self.outs, self.makes, self.attachments) = (format, outs, makes, attachments)
    }
}

extension AppModel {
    /// The vault in view, where Import's Into starts.
    var vaultInView: (account: String, id: String)? {
        if case .vault(let a, let id) = nav { return (a, id) }
        return nil
    }

    /// The vaults of `account` that take items, in the model's order.
    func writable(_ account: String) -> [VaultInfo] { vaults.filter { $0.accountId == account && $0.role != nil && $0.role != .reader } }

    /// Import the file at `url` into `account`: into `vault`, or with nil into its vaults of the same names, telling
    /// `run` how it goes. An Import sheet showing it shows the outcome; otherwise a toast and the banner say it. A lock
    /// doesn't stop an import already sent, so it says what happened rather than dropping the result, since importing
    /// again adds the items twice.
    func startImport(account: String, format: ImportFormat, url: URL, vault: String?, run: ImportRun) {
        if importRun?.finished == false { flash(t("Still importing the last file")); return }
        importRun = run
        let gen = lockGen
        Task {
            let bytes = ImportBytes()
            var read = false
            var r: ImportResult?
            var failed: Error?
            do {
                // Read again: the file may have changed since the summary read it (deleted, moved, grown).
                try await call { _ in bytes.data = try readImport(url) }
                read = true
                if gen == lockGen {
                    r = try await call { try $0.importItemsWithProgress(account: account, format: format, data: bytes.data, vault: vault, listener: run.watch) }
                    // Getting started's import step is done (UI.md "Getting started").
                    UserDefaults.standard.set(true, forKey: DesktopPrefs.setupImported)
                }
            } catch { failed = error }
            bytes.wipe()
            let lockedSince = gen != lockGen
            // Locked meanwhile, the sheet is gone; otherwise it shows the outcome if it's still up.
            let shown = !lockedSince && run.shown > 0 && importRun === run
            if !shown && importRun === run { importRun = nil }
            if !locked { reload() }
            if lockedSince {
                // Locked before anything was sent: nothing happened.
                if !read || r == nil && failed == nil { return }
                if let r {
                    // The lock screen names nothing from the vaults (the warning may name files).
                    let imported = t("Plaintext imported {n} items before it locked.", n: Int(r.items))
                    banner = !r.incomplete ? imported : imported + " " + t("Some of it may not have reached the server. Check your items before importing that file again, and keep the file until then.")
                } else {
                    banner = t("Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then.")
                }
            } else if let r {
                if shown { run.result = r; return }
                flash(t("Imported {n} items.", n: Int(r.items)))
                if let w = r.warning { banner = t(w) }
            } else if shown {
                run.failed = failed.map(errorText) ?? ""
            } else if let failed {
                show(failed)
            }
        }
    }
}

/// 1Password (.1pux), Bitwarden (.json, .zip), CSV or Credential Exchange files, parsed by the Rust importers: the format (and
/// account), then the file, what's in it and where it goes, then the import itself.
struct ImportView: View {
    /// The vault in view where Import was pressed (the item list), where Into starts.
    var shown: (account: String, id: String)?
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var format = ImportFormat.onePux
    @State private var account = ""
    @State private var picking = false
    @State private var reading = false
    @State private var error: String?
    @State private var preview: ImportPreview?
    /// Into: vaults of the same names, or `into` (a vault id).
    @State private var same = true
    @State private var into = ""
    @State private var asking = false
    /// Other apps can hand their items over here (Passwords → Export Data to Another App).
    private var receivesExchange: Bool { if #available(iOS 26, macOS 26, *) { true } else { false } }

    var body: some View {
        NavigationStack {
            Group {
                if let run = model.importRun {
                    ImportRunView(run: run, receivesExchange: receivesExchange, asking: $asking) { model.importRun = nil; dismiss() }
                } else if let preview {
                    summary(preview)
                } else {
                    choose
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Import")
            .inlineTitle()
        }
        .staysOpen(model.importRun?.finished == false)
        .holdsLinks()
        // The account of the vault in view, else the first.
        .onAppear { if account.isEmpty { account = shown.map(\.account).flatMap { a in model.accounts.contains { $0.id == a } ? a : nil } ?? model.accounts.first?.id ?? "" } }
        // A file import gives way to another app handing its items over, unless it's importing, showing what's in
        // its file or its result: then that sheet shows after Done.
        .onChanged(of: model.exchangeToken) { _, t in if t != nil && model.importRun == nil && preview == nil && !reading && error == nil { dismiss() } }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.data, .json, .commaSeparatedText, .zip]) { r in
            guard case .success(let url) = r else { return }
            load(url)
        }
        #if os(macOS)
        .frame(width: 520, height: 560)
        #endif
    }

    /// The first step: the format (and account), then the file.
    private var choose: some View {
        Form {
            Section {
                Picker("From", selection: $format) {
                    Text("1Password (.1pux)").tag(ImportFormat.onePux)
                    Text("Bitwarden (.json, .zip)").tag(ImportFormat.bitwarden)
                    Text("CSV (Chrome, Firefox, Safari, others)").tag(ImportFormat.csv)
                    Text("Credential Exchange (.json)").tag(ImportFormat.cxf)
                }
                if model.accounts.count > 1 {
                    Picker("Account", selection: $account) {
                        ForEach(model.accounts, id: \.id) { Text(accountLabel($0)).tag($0.id) }
                    }
                }
            } footer: {
                Text(t("Plaintext reads the file first and shows what's in it before importing anything. From KeePass or KeePassXC, export a CSV file.") + " " + t("Export unencrypted from your old password manager, import here, then delete the export file.") + (receivesExchange ? " " + t("Apple's Passwords and some other password managers, such as 1Password and Bitwarden, can also move your passwords and passkeys here directly: look for Export to another app.") : ""))
            }
            if reading { ProgressView().controlSize(.small).frame(maxWidth: .infinity) }
            if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            ToolbarItem(placement: .confirmationAction) {
                Button("Choose file…") { picking = true }.disabled(reading || account.isEmpty)
            }
        }
    }

    /// Reads the picked file off the main thread and shows what's in it.
    private func load(_ url: URL) {
        let (a, f, gen) = (account, format, model.lockGen)
        // Into starts on the vault in view, when it takes items; one only viewed is named.
        let view = shown.flatMap { $0.account == a ? $0.id : nil }
        let start = view.flatMap { id in model.writable(a).contains { $0.id == id } ? id : nil }
        let viewOnly = view != nil && start == nil ? model.vault(account: a, id: view!)?.name : nil
        reading = true
        error = nil
        Task {
            defer { reading = false }
            do {
                let parts = try await model.call { c in
                    var data = try readImport(url)
                    defer { wipe(&data) }
                    return try c.importPreview(account: a, format: f, data: data)
                }
                guard gen == model.lockGen else { return }
                let vaults = model.writable(a)
                into = start ?? vaults.first(where: \.isDefault)?.id ?? vaults.first?.id ?? ""
                same = true
                preview = ImportPreview(account: a, format: f, url: url, parts: parts, start: start, viewOnly: viewOnly)
            } catch { if gen == model.lockGen { self.error = errorText(error) } }
        }
    }

    /// The file's vaults, with their counts and where each goes, before anything is written.
    private func summary(_ p: ImportPreview) -> some View {
        let vaults = model.writable(p.account)
        let named = p.parts.contains(where: namedPart)
        let made = newVaults(p.parts)
        let files = p.parts.reduce(0) { $0 + Int($1.attachments) }
        // The chosen vault, when everything goes into one.
        let fallback = vaults.first(where: \.isDefault) ?? vaults.first
        let chosen = named && same ? nil : vaults.first { $0.id == into } ?? fallback
        let dest = { (part: ImportPart) -> (String, ImportTo) in
            if let chosen { return (vaultName(chosen.name), .have) }
            if let v = part.vault { return (model.vault(account: p.account, id: v).map { vaultName($0.name) } ?? t("your vault"), .have) }
            return namedPart(part) ? (part.name, .new) : (t("Your default vault"), .defaultVault)
        }
        let items = p.parts.reduce(0) { $0 + Int($1.items) }
        let bytes = p.parts.reduce(Int64(0)) { $0 + Int64($1.bytes) }
        // Picking a vault picks that choice too.
        let pick = Binding(get: { chosen?.id ?? into }, set: { into = $0; same = false })
        let vaultPicker = { (title: String) in
            Picker(title, selection: pick) { ForEach(vaults, id: \.id) { Text(vaultName($0.name)).tag($0.id) } }
        }
        return Form {
            Section {
                Text(t("{counts} in {file}", ["counts": importCounts(items, files, bytes), "file": p.url.lastPathComponent])).bold()
            }
            if named {
                Section {
                    ForEach(Array(p.parts.enumerated()), id: \.offset) { _, part in
                        let (name, to) = dest(part)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: part.name.isEmpty ? t("Without a vault") : part.name)
                            Text(importGoes(part, name: name, to: to)).font(.footnote).foregroundStyle(Palette.muted)
                        }
                    }
                }
                Section("Where it goes") {
                    Button { same = true } label: {
                        HStack(spacing: 12) {
                            radio(same)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Vaults with the same names").foregroundStyle(Palette.fg)
                                if !made.isEmpty { Text(t("Makes {names}", ["names": andList(made)])).font(.footnote).foregroundStyle(Palette.muted) }
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(same ? .isSelected : [])
                    HStack(spacing: 12) {
                        Button { same = false } label: { radio(!same) }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Put everything into")
                            .accessibilityAddTraits(same ? [] : .isSelected)
                        vaultPicker(t("Put everything into"))
                    }
                }
            } else {
                Section {
                    vaultPicker(t("Into"))
                } footer: {
                    if let name = p.viewOnly.map(vaultName) {
                        Text(fallback.map { t("You can only view {name}, so Into starts on {vault}.", ["name": name, "vault": vaultName($0.name)]) }
                            ?? t("You can only view {name}, so Into starts on your default vault.", ["name": name]))
                    }
                }
            }
            Section {
                Button(importButton(chosen == nil ? made.count : 0, into: chosen.map { vaultName($0.name) })) {
                    let outs = gather(p.parts, dest)
                    model.startImport(account: p.account, format: p.format, url: p.url, vault: chosen?.id,
                                      run: ImportRun(format: p.format, outs: outs, makes: chosen == nil && !made.isEmpty, attachments: files > 0))
                    preview = nil
                }
                .bold()
                .disabled(vaults.isEmpty)
            }
        }
        .toolbar {
            // Back to the format and the file: another one, say.
            ToolbarItem(placement: .cancellationAction) { Button("Back") { preview = nil } }
        }
    }

    private func radio(_ on: Bool) -> some View {
        Image(systemName: on ? "largecircle.fill.circle" : "circle").foregroundStyle(on ? Palette.accent : Palette.muted).font(.title3)
    }
}

/// The import itself: a bar and what it's doing until it's done, then what it did. Closing meanwhile asks whether to stop.
private struct ImportRunView: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject var run: ImportRun
    let receivesExchange: Bool
    @Binding var asking: Bool
    let done: () -> Void

    var body: some View {
        Group {
            if run.finished { report } else { running }
        }
        .onAppear { run.shown += 1 }
        .onDisappear {
            run.shown -= 1
            // Its end was shown and the sheet went (swiped away, or a lock): the next Import starts afresh.
            if run.finished && run.shown == 0 && model.importRun === run { model.importRun = nil }
        }
    }

    private var running: some View {
        Form {
            Section {
                // The bar follows the import ten times a second, while it shows.
                TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                    let s = run.watch.step
                    VStack(alignment: .leading, spacing: 10) {
                        Text(run.stopping ? t("Stopping after this item…") : s.map(importStatus) ?? (run.makes ? t("Making vaults…") : t("Importing…"))).bold()
                        ProgressView(value: s.map { importFraction($0, vaults: run.makes, attachments: run.attachments) } ?? 0)
                    }
                }
            } footer: {
                Text("Keep Plaintext open until it's done.")
            }
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Stop importing") { asking = true }.disabled(run.stopping)
            }
        }
        .confirmationDialog("Stop importing?", isPresented: $asking, titleVisibility: .visible) {
            Button("Stop", role: .destructive) {
                run.watch.stop()
                run.stopping = true
            }
            Button("Keep importing", role: .cancel) {}
        } message: {
            Text("It stops after the item it's on. What it imported by then stays in your vaults, so importing this file again would add those items twice.")
        }
        #if os(iOS)
        // The screen turning off locks the app, which would cut a long import's sync short: kept on while the bar shows.
        .onAppear { UIApplication.shared.isIdleTimerDisabled = true }
        .onDisappear { UIApplication.shared.isIdleTimerDisabled = false }
        #endif
    }

    /// What an import did: what went where (unless it stopped), and what it left out.
    private var report: some View {
        Form {
            if let r = run.result {
                if r.stopped {
                    Section {
                        Text(t("Stopped after {done} of {n} items", n: run.outs.reduce(0) { $0 + $1.items }, ["done": grouped(Int(r.items))])).font(.title3.bold())
                        Text(importStopped(Int(r.items), made: run.outs.filter { $0.to == .new }.map(\.name)))
                    }
                } else {
                    Section {
                        Text(t("Imported {n} items.", n: Int(r.items))).font(.title3.bold())
                    }
                    Section {
                        ForEach(Array(run.outs.enumerated()), id: \.offset) { _, o in
                            // After a failed upload the warning below says which attachments are missing, so no counts of them here.
                            let what = r.skipped > 0 ? t("{n} items", n: o.items) : importCounts(o.items, o.attachments, o.bytes)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: o.name)
                                Text(o.to == .new ? "\(what) · \(lower(t("New vault")))" : what).font(.footnote).foregroundStyle(Palette.muted)
                            }
                        }
                    } footer: {
                        if run.format == .onePux {
                            Text(receivesExchange ? t("1Password's export file doesn't include passkeys. To bring them over, choose Export to another app in 1Password on an iPhone or iPad and pick Plaintext.") : t("1Password's export file doesn't include passkeys, so create new ones on the sites where you used them."))
                        }
                    }
                }
                if let w = r.warning { Note(text: t(w)) }
            } else {
                Section {
                    Text("Couldn't import").font(.title3.bold())
                    Text(verbatim: run.failed ?? "")
                }
            }
        }
        .toolbar {
            ToolbarItem(placement: .confirmationAction) { Button("Done", action: done) }
        }
    }
}

#if os(macOS)
/// Quitting the Mac app (or logging out) while a file imports says so first, and offers to stop it, as on Linux; opening
/// it again may find a newer version in its place.
final class MacDelegate: NSObject, NSApplicationDelegate {
    @MainActor static weak var model: AppModel?

    /// Started while another app's password field has the keyboard (by the browser's Unlock, say): macOS wouldn't let it
    /// come in front (`Bridge.showApp`), and the lock screen's prompt would come up without the keyboard.
    func applicationDidFinishLaunching(_ n: Notification) {
        // Settings' Start at login: the menu bar icon only. SwiftUI opens no window then; one that comes up anyway, a
        // moment from now, goes.
        if Self.launchedAtLogin {
            guard UserDefaults.standard.bool(forKey: Prefs.keepRunning) else { return }
            Task { @MainActor in
                let until = Date().addingTimeInterval(5)
                while !NSApp.isActive && Date() < until { // in front: the person opened it meanwhile
                    for w in NSApp.windows where w.canBecomeMain && w.isVisible { w.close() }
                    try? await Task.sleep(for: .milliseconds(20))
                }
            }
            return
        }
        guard !NSApp.isActive, !NSApp.isHidden, IsSecureEventInputEnabled() else { return }
        Task { @MainActor in
            let until = Date().addingTimeInterval(2)
            while !NSApp.windows.contains(where: { $0.canBecomeMain && $0.isVisible }) && Date() < until { try? await Task.sleep(for: .milliseconds(20)) }
            await Bridge.showApp()
        }
    }

    /// macOS started it as the person logged in: so says the event it's launched with, which is there until launching is done.
    private static var launchedAtLogin: Bool {
        guard let e = NSAppleEventManager.shared().currentAppleEvent, e.eventID == AEEventID(kAEOpenApplication) else { return false }
        return e.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue == OSType(keyAELaunchedAsLogInItem)
    }

    /// Opened again while it runs: SwiftUI brings a window forward, and a newer version now in this one's place offers
    /// to restart into it.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        #if !DEBUG
        MainActor.assumeIsolated { Upgrade.openNewer() }
        #endif
        return true
    }

    /// `applicationShouldTerminate` waits for a Save, or asks about an import. AppKit takes another `terminate` meanwhile
    /// as the go-ahead, which would lose either.
    @MainActor private static var deciding = false

    /// Quits, unless that's being decided already. Not from inside a block of the main queue, which the wait for a Save
    /// needs: nothing would run any more.
    @MainActor static func quit() {
        RunLoop.main.perform(inModes: [.common]) { MainActor.assumeIsolated { if !deciding { NSApp.terminate(nil) } } }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated {
            Self.deciding = true
            // A Save not kept on this Mac yet: quitting waits for it, as for a sign-out, and stays if it was refused
            // (its editor is open again with what was typed).
            if let model = Self.model, model.savingHere > 0 {
                let refused = model.savesRefused
                Task { @MainActor in
                    while model.savingHere > 0 { try? await Task.sleep(for: .milliseconds(50)) }
                    let quits = model.savesRefused == refused && !Self.importing()
                    // Once AppKit's wait is over (it runs in another mode): until then a `terminate` is still the go-ahead.
                    RunLoop.main.perform(inModes: [.default]) { MainActor.assumeIsolated { Self.deciding = false } }
                    NSApp.reply(toApplicationShouldTerminate: quits)
                }
                return .terminateLater
            }
            let importing = Self.importing()
            Self.deciding = false
            return importing ? .terminateCancel : .terminateNow
        }
    }

    /// An import is running: says so, offering to stop it, and quitting waits.
    @MainActor static func importing() -> Bool {
        guard let run = model?.importRun, !run.finished else { return false }
        let a = NSAlert()
        a.messageText = t("Still importing")
        a.informativeText = t("Close Plaintext once the import is done, so nothing is left half-imported. Stopping it ends it after the item it's on.")
        a.addButton(withTitle: t("OK"))
        // Its sheet may be gone (a lock closes it): stopping is offered here too.
        if !run.stopping { a.addButton(withTitle: t("Stop importing")) }
        if a.runModal() == .alertSecondButtonReturn {
            run.watch.stop()
            run.stopping = true
        }
        return true
    }
}
#endif

/// Another app handing its items over through the system's Credential Exchange (iOS and macOS 26): the account and
/// Into, then the import, whose outcome shows on the main window.
struct ExchangeImportView: View {
    let exchange: UUID
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var account = ""
    @State private var into = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if model.accounts.count > 1 {
                        Picker("Account", selection: $account) {
                            ForEach(model.accounts, id: \.id) { Text(accountLabel($0)).tag($0.id) }
                        }
                        .onChanged(of: account) { _, _ in into = "" }
                    }
                    Picker("Into", selection: $into) {
                        Text("Your default vault").tag("")
                        ForEach(model.writable(account), id: \.id) { Text(vaultName($0.name)).tag($0.id) }
                    }
                } footer: {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Another app is ready to move its passwords, passkeys and other items to Plaintext.")
                        // The system hands over a passkey's PRF secret only since these.
                        if #unavailable(iOS 26.4, macOS 26.4) {
                            Text("Some sites encrypt your data with a passkey. Before iOS 26.4 and macOS 26.4, the key for that stays behind: update first, or keep those passkeys in the other app too.")
                        }
                    }
                }
                if busy { HStack { ProgressView().controlSize(.small); Text("Importing…") } }
                if let error { Note(text: error, icon: "exclamationmark.circle", color: Palette.danger) }
            }
            .formStyle(.grouped)
            .navigationTitle("Import")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Import") { receive() }.disabled(busy || account.isEmpty) }
            }
            .onAppear { if account.isEmpty { account = model.accounts.first?.id ?? "" } }
        }
        #if os(macOS)
        .frame(width: 480, height: 360)
        #endif
    }

    /// Fetches what the other app hands over and imports it as Credential Exchange JSON.
    private func receive() {
        guard #available(iOS 26, macOS 26, *) else { return }
        let (a, v, token) = (account, into.isEmpty ? nil : into, exchange)
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let enc = JSONEncoder()
                // CXF's dates are Unix seconds; the encoder's default counts from 2001.
                enc.dateEncodingStrategy = .secondsSince1970
                let bytes = ImportBytes()
                bytes.data = try enc.encode(try await ASCredentialImportManager().importCredentials(token: token))
                defer { bytes.wipe() }
                // Spent: this closes the sheet, so a lock and unlock can't offer the same transfer again.
                // What happens next shows on the main window.
                model.exchangeToken = nil
                do {
                    let r = try await model.call { try $0.importItems(account: a, format: .cxf, data: bytes.data, vault: v) }
                    UserDefaults.standard.set(true, forKey: DesktopPrefs.setupImported)
                    model.flash(t("Imported {n} items.", n: Int(r.items)))
                    if let w = r.warning { model.banner = t(w) }
                    model.reload()
                } catch { model.banner = errorText(error) + " " + t("Export from the other app again to try once more.") }
            } catch { self.error = errorText(error) }
        }
    }
}
