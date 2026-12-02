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

    static let separators = [("-", "Hyphens"), (".", "Periods"), ("_", "Underscores"), (" ", "Spaces"), (",", "Commas")]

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

/// The wand in a password field: opens the generator, and `use` gets the password the person picked.
struct GenerateOne: View {
    let scope: GenScope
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
            .sheet(isPresented: $open) { GeneratorSheet(scope: scope, use: use) }
    }
}

/// The generator: a live preview with its strength, another one, copy, the options and Use.
struct GeneratorSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let scope: GenScope
    let use: (String) -> Void
    @State private var opts: GenOptions
    @State private var password: String
    @State private var copied = false

    init(scope: GenScope, use: @escaping (String) -> Void) {
        self.scope = scope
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
                            model.copy(password, what: "Password")
                            copied = true
                        } label: { Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") }
                    }
                    .buttonStyle(.borderless)
                }
                Section {
                    Picker("Type", selection: $opts.kind) {
                        ForEach(scope.kinds, id: \.self) { k in
                            Text(k == .random ? "Characters" : k == .words ? "Words" : "PIN").tag(k)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    switch opts.kind {
                    case .random:
                        slider("Length", $opts.length, 8...64)
                        Toggle("Digits", isOn: $opts.digits)
                        Toggle("Symbols", isOn: $opts.symbols)
                    case .words:
                        slider("Words", $opts.words, 3...10)
                        Picker("Separator", selection: $opts.separator) {
                            ForEach(GenOptions.separators, id: \.0) { Text($0.1).tag($0.0) }
                        }
                        Toggle("Capitalize", isOn: $opts.capitalize)
                        Toggle("Add a number", isOn: $opts.number)
                    case .pin:
                        slider("Length", $opts.pinLength, 4...12)
                    }
                }
                if tooWeak {
                    Note(text: "Too weak for your account password. Make it longer or add digits or symbols.")
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Generate a password")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Use") {
                        use(password)
                        dismiss()
                    }
                    .disabled(tooWeak)
                }
            }
            .onChange(of: opts) { _, o in
                o.save(scope)
                regenerate()
            }
        }
        #if os(macOS)
        .frame(width: 440, height: 520)
        #endif
    }

    /// An account password must be at least fair (what signup and change password ask for).
    private var tooWeak: Bool { scope == .account && passwordStrength(password: password).level < 1 }

    private func slider(_ label: String, _ value: Binding<Double>, _ range: ClosedRange<Double>) -> some View {
        HStack {
            Text("\(label) \(Int(value.wrappedValue))").monospacedDigit().frame(width: 96, alignment: .leading)
            Slider(value: value, in: range, step: 1)
                .accessibilityLabel(label)
                .accessibilityValue("\(Int(value.wrappedValue))")
        }
    }

    private func regenerate() {
        password = generatePassword(recipe: opts.recipe)
        copied = false
    }
}
