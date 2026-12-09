import Foundation

/// The extension's questions that read the vaults or need no unlock, answered in the same shapes by Safari's
/// handler and the Mac app's bridge for Chrome and Firefox (extension/lib/app.js reads both).
enum Answers {
    /// The page's logins first, then everything matching the search; stops at what fits in a native message (1 MB).
    static func list(_ core: PlaintextApp, accounts: [KnownAccount], page: String?, query: String) -> [String: Any] {
        let names = Dictionary(accounts.map { ($0.id, "\($0.username)@\(URL(string: $0.server)?.host ?? $0.server)") }, uniquingKeysWith: { a, _ in a })
        let here = Set((page.map { core.loginsFor(page: $0) } ?? []).map { "\($0.accountId)/\($0.vaultId)/\($0.id)" })
        let rows: [[String: Any]] = core.items(account: nil, vault: nil, query: query, archived: false).map { s in
            [
                "account": s.accountId, "account_name": names[s.accountId] ?? "", "vault": s.vaultId, "id": s.id, "vault_name": s.vaultName, "kind": s.kind, "title": s.title,
                "username": s.subtitle, "favorite": s.favorite, "here": here.contains("\(s.accountId)/\(s.vaultId)/\(s.id)"),
                "has_password": s.hasPassword, "has_totp": s.hasTotp, "writable": false,
            ]
        }
        var size = 1024
        let fits = (rows.filter { $0["here"] as? Bool == true } + rows.filter { $0["here"] as? Bool != true }).prefix { r in
            size += ((try? JSONSerialization.data(withJSONObject: r))?.count ?? 0) + 1
            return size < 1024 * 1024
        }
        return ["rows": Array(fits), "several": core.accounts().count > 1]
    }

    static func item(_ d: ItemData) -> [String: Any] {
        [
            "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "conceal_notes": d.concealNotes,
            "sections": d.sections.map { s in ["title": s.title, "fields": s.fields.map { ["label": $0.label, "value": $0.value, "type": $0.kind] }] },
        ]
    }

    static func generate(_ r: [String: Any]) -> [String: Any] {
        let length = UInt32(min(max(r["length"] as? Int ?? 20, 8), 64))
        let pw = generatePassword(recipe: .random(length: length, digits: r["digits"] as? Bool ?? true, symbols: r["symbols"] as? Bool ?? true))
        return ["password": pw, "bits": passwordStrength(password: pw).bits]
    }

    static func totp(_ spec: String) -> Any {
        guard let t = totpCode(spec: spec) else { return NSNull() }
        return [t.code, t.remaining] as [Any]
    }
}
