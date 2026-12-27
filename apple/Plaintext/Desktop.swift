import SwiftUI

// The Mac's desktop layout (UI.md "Loading", "Desktop selection", "List width", "Getting started"), as the Linux,
// Windows and web apps have it. The iPhone and iPad keep their own: on iOS these fall back to what they had.

// MARK: Loading: no spinners on the Mac

/// Three small dots lighting up one after another, four steps a second (never every frame); still with Reduce Motion.
struct Dots: View {
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var lit = 0

    var body: some View {
        if still {
            row(-1)
        } else {
            // Not a TimelineView: a periodic one keeps the frame clock running between its steps (#1928).
            row(lit).task {
                while (try? await Task.sleep(for: .milliseconds(250))) != nil { lit = (lit + 1) % 3 }
            }
        }
    }

    private func row(_ lit: Int) -> some View {
        HStack(spacing: 3) {
            ForEach(0..<3, id: \.self) { i in Circle().frame(width: 4, height: 4).opacity(lit < 0 || lit == i ? 1 : 0.3) }
        }
        .accessibilityHidden(true)
    }
}

/// A button's label while the work it started runs. On the Mac it looks the same for the first 150 ms, then says what
/// it's doing (`doing`) with the dots, in the label's own size (the label stays, unseen, to hold it), or only the dots
/// where the words don't fit. iOS keeps its spinner.
struct Busy<Content: View>: View {
    let busy: Bool
    var doing: String?
    /// iOS: the small spinner, as in a toolbar.
    var small = false
    @ViewBuilder let label: () -> Content
    #if os(macOS)
    @State private var shown = false
    #endif

    init(_ busy: Bool, _ doing: String? = nil, small: Bool = false, @ViewBuilder label: @escaping () -> Content) {
        self.busy = busy
        self.doing = doing
        self.small = small
        self.label = label
    }

    var body: some View {
        #if os(macOS)
        let core = label()
            .opacity(shown ? 0 : 1)
            .overlay {
                if shown {
                    ViewThatFits {
                        if let doing { HStack(spacing: 5) { Text(doing).lineLimit(1); Dots() }.fixedSize() }
                        Dots()
                    }
                }
            }
        Group {
            // While it works, VoiceOver says what it's doing; otherwise the label's own name.
            if shown { core.accessibilityLabel(Text(doing ?? t("Loading…"))) } else { core }
        }
        .task(id: busy) {
            shown = false
            guard busy else { return }
            try? await Task.sleep(for: .milliseconds(150))
            if !Task.isCancelled { shown = true }
        }
        #else
        if busy { ProgressView().controlSize(small ? .small : .regular) } else { label() }
        #endif
    }
}

/// A page still reading what it shows: on the Mac, rows shaped like its own after 200 ms (a quicker read shows
/// nothing); iOS keeps its spinner.
struct Loading: View {
    var rows = 3

    var body: some View {
        #if os(macOS)
        Skeleton(rows: rows).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top).allowsHitTesting(false)
        #else
        ProgressView()
        #endif
    }
}

/// Soft static blocks in the line color where a row's icon, title, subtitle and button go. No shimmer: drawing them
/// costs nothing.
struct Skeleton: View {
    var rows = 3
    @State private var shown = false

    var body: some View {
        // Over the page's own background, so a quicker read shows nothing in between.
        VStack(spacing: 0) {
            ForEach(0..<rows, id: \.self) { _ in
                HStack(spacing: 12) {
                    block(32, 32)
                    VStack(alignment: .leading, spacing: 6) { block(150, 12); block(100, 10) }
                    Spacer(minLength: 0)
                    block(56, 22)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }
            Spacer(minLength: 0)
        }
        .background(Palette.bg)
        .opacity(shown ? 1 : 0)
        .task {
            try? await Task.sleep(for: .milliseconds(200))
            shown = true
        }
        .accessibilityElement()
        .accessibilityLabel(t("Loading…"))
    }

    private func block(_ w: CGFloat, _ h: CGFloat) -> some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Palette.line).frame(width: w, height: h)
    }
}

/// Work that takes longer: what it's doing, over a thin bar. iOS keeps its spinner beside the words.
struct Working: View {
    let text: String
    #if os(macOS)
    @State private var shown = false
    #endif

    init(text: String) { self.text = text }

    var body: some View {
        #if os(macOS)
        // After 200 ms: a quicker one shows nothing.
        VStack(alignment: .leading, spacing: 4) {
            Text(text).font(.caption).foregroundStyle(Palette.muted)
            Bar()
        }
        .opacity(shown ? 1 : 0)
        .task {
            try? await Task.sleep(for: .milliseconds(200))
            shown = true
        }
        #else
        HStack { ProgressView().controlSize(.small); Text(text) }
        #endif
    }
}

/// A thin bar without a count: it fills a step five times a second, slower as it goes (never every frame), and not at
/// all with Reduce Motion.
struct Bar: View {
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var fraction = 0.05

    var body: some View {
        ProgressView(value: fraction)
            .progressViewStyle(.linear)
            .controlSize(.small)
            .tint(Palette.accent)
            .task {
                guard !still else { return }
                while !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(200))
                    fraction += (0.9 - fraction) * 0.15
                }
            }
    }
}

/// Work on a page or sheet with no button of its own to show it, laid over it: on the Mac a thin bar along its top
/// after 150 ms, on iOS the spinner.
struct Pending: View {
    #if os(macOS)
    @State private var shown = false
    #endif

    var body: some View {
        #if os(macOS)
        VStack { if shown { Bar() }; Spacer() }
            .allowsHitTesting(false)
            .task {
                try? await Task.sleep(for: .milliseconds(150))
                shown = true
            }
        #else
        ProgressView()
        #endif
    }
}

/// Something in a row still working (an attachment opening, a version coming back): the dots on the Mac, the small
/// spinner on iOS.
struct Waiting: View {
    var body: some View {
        #if os(macOS)
        Dots().foregroundStyle(Palette.muted)
        #else
        ProgressView().controlSize(.small)
        #endif
    }
}

/// A QR code on its way: a QR-shaped outline in its place on the Mac, the spinner on iOS.
struct CodeOnItsWay: View {
    var body: some View {
        #if os(macOS)
        RoundedRectangle(cornerRadius: 12, style: .continuous)
            .stroke(Palette.line, lineWidth: 2)
            .overlay(alignment: .topLeading) { finder.padding(14) }
            .overlay(alignment: .topTrailing) { finder.padding(14) }
            .overlay(alignment: .bottomLeading) { finder.padding(14) }
            .aspectRatio(1, contentMode: .fit)
            .frame(maxWidth: 260)
            .accessibilityLabel(t("Loading…"))
        #else
        ProgressView()
        #endif
    }

    private var finder: some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(Palette.line, lineWidth: 6).frame(width: 44, height: 44)
    }
}

// MARK: Desktop logic, kept apart so it's tested (PlaintextTests)

enum Desktop {
    /// The list's narrowest width beside the item, and the item pane's narrowest.
    static let listMin: CGFloat = 300
    static let listDefault: CGFloat = 420
    static let itemMin: CGFloat = 360

    /// The list's width beside the item in panes `total` wide: as last dragged (`saved`), else a quarter of them
    /// between 300 and 420; never under 300, nor so wide the item gets under 360.
    static func listWidth(saved: CGFloat, total: CGFloat) -> CGFloat {
        let want = saved > 0 ? saved : min(max(total * 0.25, listMin), listDefault)
        return max(min(want, total - itemMin), listMin)
    }

    /// The item to select while list and item show side by side: the one selected before, else the one last selected
    /// (kept across launches), else the first; the top match when the search changed (`searched`).
    static func pick(current: String?, last: String?, keys: [String], searched: Bool) -> String? {
        if searched, let top = keys.first { return top }
        if let current, keys.contains(current) { return current }
        if let last, keys.contains(last) { return last }
        return keys.first
    }

    /// The Mac list's items picked by a click on `key` (UI.md "Selecting many"): with ⌘ it's added or taken off, with ⇧
    /// the range from `anchor` (the last one clicked or opened) in the list's order `keys`, else it alone.
    static func clicked(_ key: String, picked: Set<String>, command: Bool, shift: Bool, anchor: String?, keys: [String]) -> Set<String> {
        if command { return picked.symmetricDifference([key]) }
        if shift, let r = range(anchor, key, keys) { return r }
        return [key]
    }

    /// The items from `a` to `b` in the list's order `keys`.
    static func range(_ a: String?, _ b: String, _ keys: [String]) -> Set<String>? {
        guard let a, let i = keys.firstIndex(of: a), let j = keys.firstIndex(of: b) else { return nil }
        return Set(keys[min(i, j)...max(i, j)])
    }

    /// Getting started's step: the import until one is done or dismissed, or there are 20 items; then the browser
    /// until one pairs or it's dismissed. `withImport` false where the empty state offers its own Import.
    enum Step { case importing, browser }
    static func step(withImport: Bool, imported: Bool, items: Int, browserDismissed: Bool, paired: Bool) -> Step? {
        if withImport && !imported && items < 20 { return .importing }
        if !browserDismissed && !paired { return .browser }
        return nil
    }
}

#if os(macOS)
extension Desktop {
    /// What a key typed outside a field adds to the search: letters, digits, punctuation and spaces, not arrows,
    /// Return, Tab, Delete or Escape.
    static func searchText(_ s: String) -> String? {
        guard !s.isEmpty, s.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) && !(0xF700...0xF8FF).contains($0.value) }) else { return nil }
        return s
    }

    /// The search field just took the keyboard with text in it: the caret goes after it rather than selecting it all,
    /// so the next letter adds to the search.
    @MainActor static func caretToEnd() {
        func move() {
            guard let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.isFieldEditor else { return }
            editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
        }
        // Now, when the field has the keyboard already, and once more after AppKit selected its text on focusing.
        move()
        DispatchQueue.main.async { move() }
    }
}
#endif

enum DesktopPrefs {
    static let listWidth = "listWidth"
    static let lastSelection = "lastSelection"
    static let setupImported = "setupImported"
    static let setupBrowserDismissed = "setupBrowserDismissed"
}

#if os(macOS)

// MARK: Getting started

/// One step at a time, in a card over the item list, drawn like an item: its icon on a tile, a line of title and one
/// of what it's for, the button that does it, ✕ in its corner (UI.md "Getting started").
struct GettingStarted: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject private var bridge = Bridge.shared
    @AppStorage(DesktopPrefs.setupImported) private var imported = false
    @AppStorage(DesktopPrefs.setupBrowserDismissed) private var browserDismissed = false
    @Environment(\.openURL) private var openURL
    /// With its import step; the empty state has an Import of its own.
    var withImport = true
    let importing: () -> Void

    init(withImport: Bool = true, importing: @escaping () -> Void) {
        self.withImport = withImport
        self.importing = importing
    }

    var body: some View {
        let items = model.vaults.reduce(0) { $0 + Int($1.itemCount) }
        switch Desktop.step(withImport: withImport, imported: imported, items: items, browserDismissed: browserDismissed, paired: bridge.paired.contains { !$0.cli }) {
        case .importing?:
            card("square.and.arrow.down", t("Import your passwords"), t("From 1Password, Bitwarden or CSV."), t("Import…"), action: importing) { imported = true }
        case .browser?:
            card("globe", t("Connect your browser"), t("Fills in logins and passkeys."), t("Get the extension"), action: {
                if let u = URL(string: "https://getplaintext.org/#get-extension") { openURL(u) }
            }) { browserDismissed = true }
        case nil:
            EmptyView()
        }
    }

    private func card(_ icon: String, _ title: String, _ sub: String, _ button: String, action: @escaping () -> Void, dismiss: @escaping () -> Void) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 16, weight: .medium))
                .foregroundStyle(Palette.accent)
                .frame(width: 32, height: 32)
                .background(Palette.accent.opacity(0.12), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.body.weight(.semibold)).lineLimit(1).padding(.trailing, 14).help(title)
                Text(sub).font(.subheadline).foregroundStyle(Palette.muted).lineLimit(1).help(sub)
                Button(button, action: action).padding(.top, 6)
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Palette.line))
        .overlay(alignment: .topTrailing) {
            Button(action: dismiss) { Image(systemName: "xmark").font(.caption.weight(.semibold)).foregroundStyle(Palette.muted).frame(width: 22, height: 22) }
                .buttonStyle(.plain)
                .accessibilityLabel(t("Dismiss {title}", ["title": title]))
                .padding(4)
        }
        .frame(maxWidth: 640)
        .padding(.horizontal, 12)
        .padding(.bottom, 8)
    }
}

// MARK: Keyboard Shortcuts

/// The window's shortcuts (Help → Keyboard Shortcuts, ⌘/).
struct ShortcutsView: View {
    private let groups: [(String, [(String, String)])] = [
        (t("Items"), [
            ("⌘F", t("Search (or just start typing)")),
            ("↑ ↓", t("Previous or next item")),
            ("⌘N", t("New item")),
            ("⌘E", t("Edit the item")),
            ("⎋", t("Clear search")),
        ]),
        (t("Copy from the item"), [("⌘C", t("Password")), ("⇧⌘C", t("Username")), ("⌥⌘C", t("One-time code"))]),
        ("Plaintext", [
            ("⌘R", t("Sync now")),
            ("⌘,", t("Settings")),
            ("⌘/", t("Keyboard shortcuts")),
            ("⌃⌘L", t("Lock")),
            ("⌘Q", t("Quit")),
        ]),
    ]

    var body: some View {
        Form {
            ForEach(groups, id: \.0) { g in
                Section(g.0) {
                    ForEach(g.1, id: \.0) { k in
                        LabeledContent { Text(verbatim: k.0).font(.body.monospaced()).foregroundStyle(Palette.muted) } label: { Text(k.1) }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .fixedSize(horizontal: false, vertical: true)
    }
}
#endif
