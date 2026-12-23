import SwiftUI

/// Whose password: an account's starts on memorable words (it gets typed) and
/// can't be a PIN, which is always too weak for one; an item's starts on
/// random characters.
enum GenScope: String {
    case account, item

    var kinds: [GenOptions.Kind] { self == .account ? [.random, .words] : GenOptions.Kind.allCases }
}

/// The generator's settings, remembered per `GenScope`.
struct GenOptions: Codable, Equatable {
    enum Kind: Int, Codable, CaseIterable { case random, words, pin }
    var kind = Kind.random
    var length = 20.0
    var pinLength = 6.0
    var words = 4.0
    var digits = true
    var symbols = true
    var separator = "-"
    var capitalize = false
    var number = false

    static let separators = [("-", t("Hyphens")), (".", t("Periods")), ("_", t("Underscores")), (" ", t("Spaces")), (",", t("Commas"))]

    var recipe: Recipe {
        switch kind {
        case .random: .random(length: UInt32(length), digits: digits, symbols: symbols)
        case .words: .memorable(words: UInt32(words), separator: separator, capitalize: capitalize, number: number)
        case .pin: .pin(length: UInt32(pinLength))
        }
    }

    static func load(_ scope: GenScope) -> GenOptions {
        if let data = UserDefaults.standard.data(forKey: "gen.\(scope.rawValue)"),
           var o = try? JSONDecoder().decode(GenOptions.self, from: data) {
            o.length = o.length.clamped(8...64)
            o.pinLength = o.pinLength.clamped(4...12)
            o.words = o.words.clamped(3...10)
            if !separators.contains(where: { $0.0 == o.separator }) { o.separator = "-" }
            if !scope.kinds.contains(o.kind) { o.kind = .words }
            return o
        }
        return GenOptions(kind: scope == .account ? .words : .random)
    }

    func save(_ scope: GenScope) {
        UserDefaults.standard.set(try? JSONEncoder().encode(self), forKey: "gen.\(scope.rawValue)")
    }
}

private extension Double {
    func clamped(_ r: ClosedRange<Double>) -> Double { Swift.min(Swift.max(self, r.lowerBound), r.upperBound) }
}

/// A new password from the last settings used for `scope`. A new item
/// (`prefill`) never starts with a PIN, even when the last one generated was,
/// so a PIN picked for a card doesn't become every new login's password.
func generateFor(_ scope: GenScope, prefill: Bool = false) -> String {
    var o = GenOptions.load(scope)
    if prefill, o.kind == .pin { o.kind = .random }
    return generatePassword(recipe: o.recipe)
}

/// The wand in a password field: opens the generator, and `use` gets the password the person picked. `site`: the website
/// it's for, for the history.
struct GenerateOne: View {
    let scope: GenScope
    var site = ""
    let use: (String) -> Void
    @State private var open = false

    var body: some View {
        Button { open = true } label: { Image(systemName: "wand.and.stars") }
            .buttonStyle(.borderless)
            .foregroundStyle(Palette.accent)
            .accessibilityLabel("Generate a password")
            #if os(macOS)
            .help("Generate a password") // a tooltip; on iOS it would only repeat the label to VoiceOver
            #endif
            .sheet(isPresented: $open) { GeneratorSheet(scope: scope, site: site, use: use).holdsLinks() }
    }
}

/// The generator: a live preview with its strength, another one, copy, the options and Use.
struct GeneratorSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let scope: GenScope
    let site: String
    let use: (String) -> Void
    @State private var opts: GenOptions
    @State private var password: String
    @State private var copied = false

    init(scope: GenScope, site: String = "", use: @escaping (String) -> Void) {
        self.scope = scope
        self.site = site
        self.use = use
        let o = GenOptions.load(scope)
        _opts = State(initialValue: o)
        _password = State(initialValue: generatePassword(recipe: o.recipe))
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(password)
                        .font(.title3.monospaced())
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                    StrengthMeter(password: password)
                    HStack {
                        Button(action: regenerate) { Label("Another one", systemImage: "arrow.clockwise") }
                        Spacer()
                        Button {
                            model.copy(password, what: t("Password"))
                            used()
                            copied = true
                        } label: { Label(copied ? t("Copied") : t("Copy"), systemImage: copied ? "checkmark" : "doc.on.doc") }
                    }
                    .buttonStyle(.borderless)
                }
                Section {
                    Picker("Type", selection: $opts.kind) {
                        ForEach(scope.kinds, id: \.self) { k in
                            Text(k == .random ? t("Characters") : k == .words ? t("Words") : t("PIN")).tag(k)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    switch opts.kind {
                    case .random:
                        slider(t("Length"), $opts.length, 8...64)
                        Toggle("Digits", isOn: $opts.digits)
                        Toggle("Symbols", isOn: $opts.symbols)
                    case .words:
                        slider(t("Words"), $opts.words, 3...10)
                        Picker("Separator", selection: $opts.separator) {
                            ForEach(GenOptions.separators, id: \.0) { Text($0.1).tag($0.0) }
                        }
                        Toggle("Capitalize", isOn: $opts.capitalize)
                        Toggle("Add a number", isOn: $opts.number)
                    case .pin:
                        slider(t("Length"), $opts.pinLength, 4...12)
                    }
                }
                if tooWeak {
                    Note(text: t("Too weak for your account password. Make it longer or add digits or symbols."))
                }
                if scope == .item { NavigationLink("Generator history") { GeneratorHistory() } }
            }
            .formStyle(.grouped)
            .navigationTitle("Generate a password")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Use") {
                        used()
                        use(password)
                        dismiss()
                    }
                    .disabled(tooWeak)
                }
            }
            .onChanged(of: opts) { _, o in
                o.save(scope)
                regenerate()
            }
        }
        #if os(macOS)
        .frame(width: 440, height: 520)
        #endif
    }

    /// It goes into the history, unless it's an account's own password, which opens the history.
    private func used() {
        if scope == .item { model.core.recordGenerated(value: password, username: false, site: site) }
    }

    /// An account password must be at least fair (what signup and change password ask for).
    private var tooWeak: Bool { scope == .account && passwordStrength(password: password).level < 1 }

    private func slider(_ label: String, _ value: Binding<Double>, _ range: ClosedRange<Double>) -> some View {
        HStack {
            Text(verbatim: "\(label) \(Int(value.wrappedValue))").monospacedDigit().frame(width: 96, alignment: .leading)
            Slider(value: value, in: range, step: 1)
                .accessibilityLabel(label)
                .accessibilityValue(String(Int(value.wrappedValue)))
        }
    }

    private func regenerate() {
        password = generatePassword(recipe: opts.recipe)
        copied = false
    }
}

/// The wand in a username field: a made-up one, or one of the person's own from their Identity items.
struct GenerateUsername: View {
    let site: String
    let use: (String) -> Void
    @State private var open = false

    var body: some View {
        Button { open = true } label: { Image(systemName: "wand.and.stars") }
            .buttonStyle(.borderless)
            .foregroundStyle(Palette.accent)
            .accessibilityLabel("Generate a username")
            #if os(macOS)
            .help("Generate a username")
            #endif
            .sheet(isPresented: $open) { UsernameSheet(site: site, use: use).holdsLinks() }
    }
}

struct UsernameSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let site: String
    let use: (String) -> Void
    @State private var name = generatePassword(recipe: .username)
    @State private var copied = false
    @State private var own: [OwnName] = []

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(name).font(.title3.monospaced()).frame(maxWidth: .infinity, alignment: .leading)
                    HStack {
                        Button {
                            name = generatePassword(recipe: .username)
                            copied = false
                        } label: { Label("Another one", systemImage: "arrow.clockwise") }
                        Spacer()
                        Button {
                            model.copy(name, what: t("Username"))
                            used()
                            copied = true
                        } label: { Label(copied ? t("Copied") : t("Copy"), systemImage: copied ? "checkmark" : "doc.on.doc") }
                    }
                    .buttonStyle(.borderless)
                }
                if !own.isEmpty {
                    Section("From your identities") {
                        ForEach(own, id: \.value) { n in
                            Button {
                                use(n.value)
                                dismiss()
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: n.value).foregroundStyle(Palette.fg)
                                    Text(verbatim: n.title).font(.caption).foregroundStyle(Palette.muted)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                NavigationLink("Generator history") { GeneratorHistory() }
            }
            .formStyle(.grouped)
            .navigationTitle("Generate a username")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Use") {
                        used()
                        use(name)
                        dismiss()
                    }
                }
            }
            .task { own = (try? await model.call { $0.ownNames() }) ?? [] }
        }
        #if os(macOS)
        .frame(width: 440, height: 420)
        #endif
    }

    private func used() { model.core.recordGenerated(value: name, username: true, site: site) }
}

/// What was generated and used here in the last 30 days (UI.md "The generator"), passwords hidden until revealed.
struct GeneratorHistory: View {
    @EnvironmentObject var model: AppModel
    @State private var all: [GeneratedValue]?
    @State private var clearing = false

    var body: some View {
        Form {
            Section {
                if let all {
                    if all.isEmpty { Text("Nothing here yet. What you copy or use from the generator shows up here.").foregroundStyle(Palette.muted) }
                    ForEach(all, id: \.self) { GeneratedRow(made: $0) }
                }
            } footer: {
                Text("Passwords and usernames you generated and used in the last 30 days. They stay on this device.")
            }
            if all?.isEmpty == false {
                Button("Clear history", role: .destructive) { clearing = true }
                    .foregroundStyle(Palette.danger)
                    .confirmationDialog("Clear the generator history?", isPresented: $clearing, titleVisibility: .visible) {
                        Button("Clear history", role: .destructive) {
                            do {
                                try model.core.clearGeneratedHistory()
                                all = []
                            } catch {
                                model.show(error)
                            }
                        }
                    } message: {
                        Text("What’s in it is gone for good. Passwords you saved stay in your vaults.")
                    }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Generator history")
        .inlineTitle()
        .task { all = (try? await model.call { $0.generatedHistory() }) ?? [] }
    }
}

private struct GeneratedRow: View {
    @EnvironmentObject var model: AppModel
    let made: GeneratedValue
    @State private var reveal = false

    var body: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: made.username || reveal ? made.value : "••••••••••")
                    .font(.body.monospaced())
                    .accessibilityLabel(made.username || reveal ? made.value : t("Password"))
                Text(verbatim: about).font(.caption).foregroundStyle(Palette.muted)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !made.username {
                Button { reveal.toggle() } label: { Image(systemName: reveal ? "eye.slash" : "eye") }
                    .accessibilityLabel(reveal ? t("Hide password") : t("Show password"))
            }
            Button { model.copy(made.value, what: made.username ? t("Username") : t("Password")) } label: { Image(systemName: "doc.on.doc") }
                .accessibilityLabel(made.username ? t("Copy username") : t("Copy password"))
        }
        .buttonStyle(.borderless)
    }

    private var about: String {
        let when = Date(timeIntervalSince1970: TimeInterval(made.at)).formatted(date: .abbreviated, time: .shortened)
        return [made.site, made.username ? t("Username") : "", when].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}
