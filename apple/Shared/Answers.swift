import Foundation

/// The ffi's `brandTile`, apart from `Answers.brandTile`'s name.
private func plaintextBrandTile(_ slug: String, dark: Bool) -> BrandTile? { brandTile(slug: slug, dark: dark) }

/// The extension's questions that read the vaults or need no unlock, answered in the same shapes by Safari's
/// handler and the Mac app's bridge for Chrome and Firefox (extension/lib/app.js reads both).
enum Answers {
    /// The page's logins first, then everything matching the search; stops at what fits in a native message (1 MB).
    static func list(_ core: PlaintextApp, accounts: [KnownAccount], page: String?, query: String) -> [String: Any] {
        let names = Dictionary(accounts.map { ($0.id, "\($0.username)@\(URL(string: $0.server)?.host ?? $0.server)") }, uniquingKeysWith: { a, _ in a })
        let here = Set((page.map { core.loginsFor(page: $0) } ?? []).map { "\($0.accountId)/\($0.vaultId)/\($0.id)" })
        let rows: [[String: Any]] = core.items(account: nil, vault: nil, query: query, archived: false).map { s in
            [
                "account": s.accountId, "account_name": names[s.accountId] ?? "", "vault": s.vaultId, "id": s.id, "vault_name": s.vaultName, "kind": s.kind, "title": s.title, "brand": s.brand,
                "username": s.subtitle, "favorite": s.favorite, "here": here.contains("\(s.accountId)/\(s.vaultId)/\(s.id)"),
                "has_password": s.hasPassword, "has_totp": s.hasTotp, "sign_in": s.signIn, "writable": false,
            ]
        }
        var size = 1024
        let fits = (rows.filter { $0["here"] as? Bool == true } + rows.filter { $0["here"] as? Bool != true }).prefix { r in
            size += ((try? JSONSerialization.data(withJSONObject: r))?.count ?? 0) + 1
            return size < 1024 * 1024
        }
        return ["rows": Array(fits), "several": core.accounts().count > 1]
    }

    /// A built-in logo's tile for the extension (lib/ui.js), by `slug` or else an item's `title` and `urls`, in the
    /// shape the WebAssembly's `brandTile` gives (wasm/src/extension.rs `brand_tile`), or nil.
    static func brandTile(_ msg: [String: Any]) -> Any {
        let slug = msg["slug"] as? String ?? itemBrand(title: msg["title"] as? String ?? "", urls: msg["urls"] as? [String] ?? [], kind: "", sections: [])
        guard let light = plaintextBrandTile(slug, dark: false), let dark = plaintextBrandTile(slug, dark: true) else { return NSNull() }
        let hex = { (c: UInt32) in String(format: "#%06x", c) }
        let mode = { (t: BrandTile) -> [String: Any] in ["fill": hex(t.fill), "glyph": hex(t.glyph), "border": t.border.map(hex) ?? NSNull()] }
        return [
            "slug": light.slug, "title": light.title, "w": light.w, "h": light.h, "path": light.path,
            "layers": light.layers.map { ["color": hex($0.color), "path": $0.path] }, "light": mode(light), "dark": mode(dark),
        ]
    }

    static func item(_ d: ItemData) -> [String: Any] {
        [
            "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "conceal_notes": d.concealNotes,
            "sections": shownSections(kind: d.kind, sections: d.sections).map { s in ["title": s.title, "fields": s.fields.map { ["label": $0.label, "value": $0.value, "type": $0.kind] }] },
        ]
    }

    /// The Identity items' usernames and addresses, for a new account's username.
    static func ownNames(_ core: PlaintextApp) -> [[String: Any]] { core.ownNames().map { ["value": $0.value, "title": $0.title] } }

    /// Characters, words (`type: "memorable"`) or a username, within what the app's own generator offers.
    static func generate(_ r: [String: Any]) -> [String: Any] {
        let recipe: Recipe
        if r["type"] as? String == "memorable" {
            let asked = r["separator"] as? String ?? "-"
            let separator = ["-", ".", "_", " ", ","].contains(asked) ? asked : "-"
            let words = UInt32(min(max(r["words"] as? Int ?? 4, 3), 10))
            recipe = .memorable(words: words, separator: separator, capitalize: r["capitalize"] as? Bool ?? false, number: r["number"] as? Bool ?? false)
        } else if r["type"] as? String == "username" {
            recipe = .username
        } else {
            recipe = .random(length: UInt32(min(max(r["length"] as? Int ?? 20, 8), 64)), digits: r["digits"] as? Bool ?? true, symbols: r["symbols"] as? Bool ?? true)
        }
        let pw = generatePassword(recipe: recipe)
        return ["password": pw, "bits": passwordStrength(password: pw).bits]
    }

    /// Where the popup's New login can go: the open accounts' vaults that take new items.
    static func vaults(_ core: PlaintextApp, accounts: [KnownAccount]) -> [[String: Any]] {
        let names = Dictionary(accounts.map { ($0.id, "\($0.username)@\(URL(string: $0.server)?.host ?? $0.server)") }, uniquingKeysWith: { a, _ in a })
        let open = Set(core.accounts().map(\.id))
        return core.vaults().filter { open.contains($0.accountId) && ($0.role == .writer || $0.role == .owner) }.map {
            ["key": $0.accountId, "account": names[$0.accountId] ?? "", "id": $0.id, "name": $0.name, "default": $0.isDefault]
        }
    }

    /// The popup's New login, from only these fields. Saved under an id the app made (`putItem(id: nil)`, or Safari's
    /// `newItemId`), so it never changes another item.
    static func newLogin(_ msg: [String: Any]) -> ItemData {
        let str = { (k: String) in msg[k] as? String ?? "" }
        var d = itemTemplate(kind: "login")
        (d.title, d.username, d.password, d.notes) = (str("title"), str("username"), str("password"), str("notes"))
        d.urls = str("url").isEmpty ? [] : [str("url")]
        d.exactHost = msg["exact"] as? Bool ?? AppGroup.newExact
        return d
    }

    static func totp(_ spec: String) -> Any {
        guard let t = totpCode(spec: spec) else { return NSNull() }
        return [t.code, t.remaining, t.next] as [Any]
    }
}
