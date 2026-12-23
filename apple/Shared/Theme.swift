import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

extension Color {
    /// A color with a light and a dark variant (UI.md tokens).
    init(light: UInt32, dark: UInt32) {
        func rgb(_ v: UInt32) -> (CGFloat, CGFloat, CGFloat) {
            (CGFloat((v >> 16) & 0xff) / 255, CGFloat((v >> 8) & 0xff) / 255, CGFloat(v & 0xff) / 255)
        }
        let (l, d) = (rgb(light), rgb(dark))
        #if os(iOS)
        self.init(uiColor: UIColor { t in
            let c = t.userInterfaceStyle == .dark ? d : l
            return UIColor(red: c.0, green: c.1, blue: c.2, alpha: 1)
        })
        #else
        self.init(nsColor: NSColor(name: nil) { a in
            let c = a.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? d : l
            return NSColor(srgbRed: c.0, green: c.1, blue: c.2, alpha: 1)
        })
        #endif
    }
}

enum Palette {
    static let bg = Color(light: 0xfbfbf8, dark: 0x111110)
    static let surface = Color(light: 0xf3f2ec, dark: 0x191917)
    static let code = Color(light: 0xefeee7, dark: 0x1d1d1b)
    static let line = Color(light: 0xe4e3dc, dark: 0x282825)
    static let fg = Color(light: 0x1b1b19, dark: 0xecebe5)
    static let muted = Color(light: 0x66665f, dark: 0x9a9991)
    static let accent = Color(light: 0x1f7a4d, dark: 0x4cc38a)
    static let accentFg = Color(light: 0xffffff, dark: 0x0d1f16)
    static let warn = Color(light: 0xb4561c, dark: 0xf0a060)
    static let danger = Color(light: 0xb42318, dark: 0xf97066)
}

/// `plain` + `text`, monospace and bold.
struct Wordmark: View {
    var size: CGFloat = 34
    var body: some View {
        (Text(verbatim: "plain").foregroundColor(Palette.fg) + Text(verbatim: "text").foregroundColor(Palette.accent))
            .font(.system(size: size, weight: .bold, design: .monospaced))
            .accessibilityLabel("Plaintext")
    }
}

/// The first letter of the title on a tint derived from the title: an item's tile
/// when it has neither a built-in logo nor its website's icon (`ItemTile`).
struct Monogram: View {
    let title: String
    var size: CGFloat = 40
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let hue = Double(title.lowercased().unicodeScalars.reduce(UInt32(7)) { ($0 &* 31) &+ $1.value } % 360) / 360
        RoundedRectangle(cornerRadius: size * 0.26, style: .continuous)
            .fill(Color(hue: hue, saturation: 0.32, brightness: 0.78).opacity(scheme == .dark ? 0.22 : 0.35))
            .overlay(
                Text(title.first.map { String($0).uppercased() } ?? "•")
                    .font(.system(size: size * 0.45, weight: .semibold, design: .rounded))
                    .foregroundStyle(Color(hue: hue, saturation: scheme == .dark ? 0.35 : 0.55, brightness: scheme == .dark ? 0.9 : 0.42))
            )
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// An item's tile (UI.md "Icons"), first match wins: its built-in brand logo (`brand`, an `ItemSummary.brand`) on the
/// brand's color, its website's own icon (`site`, a PNG the shared Rust made, which the app's `SiteIcons` hands over)
/// on white, else the monogram.
struct ItemTile: View {
    let title: String
    var brand = ""
    var site: CGImage?
    var size: CGFloat = 40
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * 0.26, style: .continuous)
        Group {
            if let tile = Brands.tile(brand, dark: scheme == .dark) {
                shape.fill(Color(rgb: tile.fill))
                    .overlay { if let b = tile.border { shape.strokeBorder(Color(rgb: b), lineWidth: 1) } }
                    .overlay { Canvas { ctx, box in Brands.draw(tile, in: box.width, on: &ctx) } }
            } else if let site {
                shape.fill(Color.white)
                    .overlay { if scheme != .dark { shape.strokeBorder(Color(rgb: 0xe4e3dc), lineWidth: 1) } }
                    .overlay { Image(decorative: site, scale: 1).resizable().interpolation(.medium).frame(width: size * 0.66, height: size * 0.66) }
            } else {
                Monogram(title: title, size: size)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

extension Color {
    /// `0xRRGGBB`, as the shared Rust gives a logo's colors.
    init(rgb v: UInt32) {
        self.init(.sRGB, red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
    }
}

/// The built-in logos (the ffi's `brand_tile`), drawn alike in every app: the logo at 56% of the tile, in the colors
/// the shared Rust picked. Tiles and parsed paths are kept by slug, since rows ask on every redraw.
@MainActor
enum Brands {
    private static var tiles: [String: BrandTile?] = [:]
    private static var paths: [String: Path?] = [:]

    static func tile(_ slug: String, dark: Bool) -> BrandTile? {
        guard !slug.isEmpty else { return nil }
        let key = "\(slug) \(dark)"
        if let t = tiles[key] { return t }
        let t = brandTile(slug: slug, dark: dark)
        tiles[key] = .some(t)
        return t
    }

    static func draw(_ t: BrandTile, in side: CGFloat, on ctx: inout GraphicsContext) {
        let (w, h) = (CGFloat(t.w), CGFloat(t.h))
        let k = side * 0.56 / max(w, h)
        let fit = CGAffineTransform(translationX: (side - w * k) / 2, y: (side - h * k) / 2).scaledBy(x: k, y: k)
        let layers = t.layers.isEmpty ? [(t.slug, t.path, t.glyph)] : t.layers.enumerated().map { ("\(t.slug)#\($0.offset)", $0.element.path, $0.element.color) }
        for (key, d, color) in layers {
            if paths[key] == nil { paths[key] = .some(path(d)) }
            guard let p = paths[key] ?? nil else { continue }
            ctx.fill(p.applying(fit), with: .color(Color(rgb: color)))
        }
    }

    /// The ffi's plain path data: absolute M, L, Q, C and Z, each with its own numbers. Nil for anything else.
    static func path(_ d: String) -> Path? {
        var p = Path()
        var cmd: Character?
        var n: [CGFloat] = []
        func flush() -> Bool {
            guard let c = cmd else { return n.isEmpty }
            let pt = { (i: Int) in CGPoint(x: n[i], y: n[i + 1]) }
            switch (c, n.count) {
            case ("M", 2): p.move(to: pt(0))
            case ("L", 2): p.addLine(to: pt(0))
            case ("Q", 4): p.addQuadCurve(to: pt(2), control: pt(0))
            case ("C", 6): p.addCurve(to: pt(4), control1: pt(0), control2: pt(2))
            case ("Z", 0): p.closeSubpath()
            default: return false
            }
            n = []
            return true
        }
        for token in d.split(whereSeparator: { $0 == " " || $0 == "," }) {
            var rest = Substring(token)
            if let c = rest.first, c.isLetter {
                guard flush() else { return nil }
                cmd = c
                rest = rest.dropFirst()
            }
            if rest.isEmpty { continue }
            guard let v = Double(rest) else { return nil }
            n.append(CGFloat(v))
        }
        guard flush(), !p.isEmpty else { return nil }
        return p
    }
}

/// SF Symbols for item kinds, shared by the kind picker, rows and detail; `icon`: the picture of the template it's from
/// (`templateIcons`), if any.
func kindIcon(_ kind: String, _ icon: String = "") -> String {
    switch icon {
    case "key": return "key"
    case "home": return "house"
    case "heart": return "heart"
    case "star": return "star"
    case "people": return "person.2"
    case "phone": return "phone"
    case "mail": return "envelope"
    case "calendar": return "calendar"
    case "clock": return "clock"
    case "camera": return "camera"
    case "computer": return "desktopcomputer"
    case "document": return "doc.text"
    case "game": return "gamecontroller"
    case "music": return "music.note"
    case "plane": return "airplane"
    case "place": return "mappin.and.ellipse"
    default: break
    }
    switch kind {
    case "login": return "person.badge.key"
    case "password": return "key"
    case "note": return "note.text"
    case "card": return "creditcard"
    case "identity": return "person.text.rectangle"
    case "document": return "doc"
    case "ssh_key": return "terminal"
    case "api_credential": return "chevron.left.forwardslash.chevron.right"
    case "bank": return "building.columns"
    case "database": return "cylinder.split.1x2"
    case "server": return "server.rack"
    case "wifi": return "wifi"
    case "passport": return "globe"
    case "driver_license": return "car"
    case "membership": return "wallet.pass"
    case "crypto_wallet": return "bitcoinsign.circle"
    case "software_license": return "checkmark.seal"
    default: return "square.dashed"
    }
}

/// The sidebar's name for a kind of item, as the Linux app's says it.
func kindPlural(_ kind: String) -> String {
    switch kind {
    case "login": return t("Logins")
    case "password": return t("Passwords")
    case "note": return t("Secure Notes")
    case "card": return t("Payment Cards")
    case "identity": return t("Identities")
    case "document": return t("Documents")
    case "ssh_key": return t("SSH Keys")
    case "api_credential": return t("API Credentials")
    case "bank": return t("Bank Accounts")
    case "database": return t("Databases")
    case "server": return t("Servers")
    case "wifi": return t("Wi-Fi Networks")
    case "passport": return t("Passports")
    case "driver_license": return t("Driver Licenses")
    case "membership": return t("Memberships")
    case "crypto_wallet": return t("Crypto Wallets")
    case "software_license": return t("Software Licenses")
    // Someone's own kind, or one newer than this app: its name.
    default: return kindName(kind)
    }
}

/// A built-in kind's name in the app's language; someone's own (`ownKind`) as they typed it.
func kindName(_ kind: String) -> String {
    ownKind(kind: kind) ?? itemKinds().first { $0.id == kind }.map { t($0.name) } ?? kind
}

struct PrimaryButtonStyle: ButtonStyle {
    /// Working: the button stays disabled but keeps its full color, so the spinner in it is plain to see.
    var busy = false
    @Environment(\.isEnabled) private var enabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.headline)
            .frame(maxWidth: .infinity, minHeight: 50)
            .foregroundStyle(Palette.accentFg)
            .background(Palette.accent.opacity(enabled || busy ? (configuration.isPressed ? 0.8 : 1) : 0.4), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

struct SecondaryButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.headline)
            .frame(maxWidth: .infinity, minHeight: 50)
            .foregroundStyle(Palette.accent)
            .background(Palette.surface.opacity(configuration.isPressed ? 0.6 : 1), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Palette.line))
    }
}

/// Secrets, codes and fingerprints: monospace on the `code` background.
struct CodeBlock: View {
    let text: String
    var size: Font = .title3
    var body: some View {
        Text(text)
            .font(size.monospaced())
            .foregroundStyle(Palette.fg)
            .multilineTextAlignment(.center)
            .padding(14)
            .frame(maxWidth: .infinity)
            .background(Palette.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

/// A one-line warning (`warn` color) or note under a field.
struct Note: View {
    let text: String
    var icon = "exclamationmark.triangle"
    var color = Palette.warn
    var body: some View {
        Label(text, systemImage: icon).font(.footnote).foregroundStyle(color)
    }
}

/// Strength as four bars plus a word.
struct StrengthMeter: View {
    let password: String
    var body: some View {
        let s = passwordStrength(password: password)
        let words = [t("Weak"), t("Fair"), t("Good"), t("Strong")]
        let colors = [Palette.danger, Palette.warn, Palette.accent, Palette.accent]
        HStack(spacing: 8) {
            HStack(spacing: 3) {
                ForEach(0..<4) { i in
                    Capsule().fill(password.isEmpty || i > Int(s.level) ? Palette.line : colors[Int(s.level)]).frame(height: 4)
                }
            }
            Text(password.isEmpty ? " " : words[Int(s.level)]).font(.caption).foregroundStyle(Palette.muted).frame(width: 48, alignment: .trailing)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(password.isEmpty ? t("No password yet") : t("Strength: {strength}", ["strength": words[Int(s.level)]]))
    }
}
