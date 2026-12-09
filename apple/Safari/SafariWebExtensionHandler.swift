import AppKit
import SafariServices

/// The Safari extension's way into the vaults (extension/safari.js asks here
/// through native messaging). Accounts open from the app's own copies after
/// Touch ID, through the session the app keeps in the keychain, and stay open in
/// this process until the Mac or the app locks, or the app's auto-lock time
/// passes without use. A page
/// gets one login at a time, and only one saved for it.
final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        let msg = (context.inputItems.first as? NSExtensionItem)?.userInfo?[SFExtensionMessageKey] as? [String: Any] ?? [:]
        Task { @MainActor in
            let reply: [String: Any]
            do {
                reply = ["ok": try await Vaults.shared.answer(msg)]
            } catch {
                reply = ["error": ["name": Vaults.name(error), "message": errorText(error)]]
            }
            let out = NSExtensionItem()
            out.userInfo = [SFExtensionMessageKey: reply]
            context.completeRequest(returningItems: [out])
        }
    }
}

struct Refused: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
}

@MainActor
final class Vaults {
    static let shared = Vaults()
    let core = PlaintextApp(dir: AppGroup.dataDirectory().path, device: "Safari")
    private var lastUse = Date.distantPast
    /// Accounts the server signed out while open here, for the popup to say so.
    private var signedOut = Set<String>()

    private init() {
        // Like the app: locking the Mac locks Safari's Plaintext too.
        DistributedNotificationCenter.default().addObserver(forName: .init("com.apple.screenIsLocked"), object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { Vaults.shared.core.lock(endSessions: false) }
        }
    }

    /// The app's auto-lock time; "immediately" still allows the popup a minute.
    private var lockAfter: TimeInterval {
        let m = AppGroup.defaults.object(forKey: "autoLockMinutes") as? Int ?? 10
        return TimeInterval(max(m, 1) * 60)
    }

    /// Names the popup's `explain` knows.
    static func name(_ e: Error) -> String {
        switch e as? PlaintextError {
        case .Locked: return "locked"
        case .Network: return "network"
        case .SignedOut: return "signed_out"
        case .NotFound: return "not_found"
        default: return "refused"
        }
    }

    func answer(_ msg: [String: Any]) async throws -> Any {
        let appLocked = Date(timeIntervalSince1970: AppGroup.defaults.double(forKey: "lockedAt"))
        if core.isUnlocked(), Date().timeIntervalSince(lastUse) > lockAfter || appLocked > lastUse { core.lock(endSessions: false) }
        // Signed out in the app, or its Touch ID unlock turned off: the keychain no
        // longer keeps that session, so neither does Safari.
        let kept = Set(AppGroup.accounts.filter(Keychain.hasSession).map(\.id))
        for a in core.accounts() where !kept.contains(a.id) { core.forget(account: a.id) }
        let action = msg["action"] as? String ?? ""
        switch action {
        case "status": return status()
        case "unlock":
            if !core.isUnlocked() {
                if let problem = await AppGroup.unlock(core, reason: "unlock Plaintext in Safari") { throw Refused(problem) }
                // Opened from the copies; the next list has what the server has.
                signedOut.subtract(core.accounts().map(\.id))
                Task { signedOut.formUnion(await AppGroup.catchUp(core)) }
            }
            lastUse = Date()
            return core.accounts().map { ["key": $0.id, "ok": true] }
        case "lock":
            core.lock(endSessions: false)
            return true
        case "generate":
            let r = msg["recipe"] as? [String: Any] ?? [:]
            let length = UInt32(min(max(r["length"] as? Int ?? 20, 8), 64))
            let pw = generatePassword(recipe: .random(length: length, digits: r["digits"] as? Bool ?? true, symbols: r["symbols"] as? Bool ?? true))
            return ["password": pw, "bits": passwordStrength(password: pw).bits]
        case "totp":
            guard let t = totpCode(spec: msg["spec"] as? String ?? "") else { return NSNull() }
            return [t.code, t.remaining] as [Any]
        case "copied":
            // safari.js sets an alarm for the app's time (this process doesn't live
            // that long) and then asks to clear it, unless something else was copied since.
            let seconds = AppGroup.defaults.object(forKey: "clipboardSeconds") as? Int ?? 90
            return ["count": NSPasteboard.general.changeCount, "seconds": max(seconds, 30)]
        case "clearClipboard":
            let pb = NSPasteboard.general
            if pb.changeCount == msg["count"] as? Int { pb.clearContents() }
            return true
        case "open":
            // The popup's Open Plaintext: this app, from Plaintext.app/Contents/PlugIns/Safari.appex.
            let app = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            _ = try await NSWorkspace.shared.openApplication(at: app, configuration: NSWorkspace.OpenConfiguration())
            return true
        default: break
        }
        // Everything below reads the vaults.
        guard core.isUnlocked() else { throw PlaintextError.Locked(message: "Unlock Plaintext first.") }
        lastUse = Date()
        let str = { (k: String) in msg[k] as? String ?? "" }
        switch action {
        case "list": return list(page: msg["page"] as? String, query: str("query"))
        case "item":
            let d = try core.item(account: str("key"), vault: str("vault"), id: str("id"))
            return [
                "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "conceal_notes": d.concealNotes,
                "sections": d.sections.map { s in ["title": s.title, "fields": s.fields.map { ["label": $0.label, "value": $0.value, "type": $0.kind] }] },
            ] as [String: Any]
        case "fill":
            let f = try core.fillLogin(account: str("key"), vault: str("vault"), id: str("id"), page: str("page"))
            return ["username": f.username, "password": f.password]
        default:
            throw Refused("Do this in the Plaintext app.")
        }
    }

    private func status() -> [String: Any] {
        let open = Set(core.accounts().map(\.id))
        // What the app's setting calls it: a Mac without Touch ID unlocks with a paired Apple Watch or its password.
        let unlock = "Unlock with \(Biometrics.name ?? Biometrics.fallback)"
        let accounts: [[String: Any]] = AppGroup.accounts.map { k in
            var row: [String: Any] = ["key": k.id, "server": k.server, "username": k.username, "unlocked": open.contains(k.id)]
            if signedOut.contains(k.id), !open.contains(k.id) {
                row["error"] = ["name": "signed_out", "message": "This Mac was signed out of this account. Open Plaintext and sign in again."]
            } else if !open.contains(k.id), !Keychain.hasSession(for: k) {
                row["error"] = ["name": "refused", "message": "Turn on “\(unlock)” in Plaintext's settings and unlock the app once to use this account here."]
            }
            return row
        }
        return ["native": true, "accounts": accounts, "unlock": unlock]
    }

    /// The page's logins first, then everything matching the search.
    private func list(page: String?, query: String) -> [String: Any] {
        let names = Dictionary(AppGroup.accounts.map { ($0.id, "\($0.username)@\(URL(string: $0.server)?.host ?? $0.server)") }, uniquingKeysWith: { a, _ in a })
        let here = Set((page.map { core.loginsFor(page: $0) } ?? []).map { "\($0.accountId)/\($0.vaultId)/\($0.id)" })
        let rows: [[String: Any]] = core.items(account: nil, vault: nil, query: query, archived: false).map { s in
            [
                "account": s.accountId, "account_name": names[s.accountId] ?? "", "vault": s.vaultId, "id": s.id, "vault_name": s.vaultName, "kind": s.kind, "title": s.title,
                "username": s.subtitle, "favorite": s.favorite, "here": here.contains("\(s.accountId)/\(s.vaultId)/\(s.id)"),
                "has_password": s.hasPassword, "has_totp": s.hasTotp, "writable": false,
            ]
        }
        return ["rows": rows.filter { $0["here"] as? Bool == true } + rows.filter { $0["here"] as? Bool != true }, "several": core.accounts().count > 1]
    }
}
