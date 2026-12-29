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
    /// The ids `newItemId` gave the popup's New login editors: only these save through `addItem`.
    private var issued = Set<String>()

    private init() {
        // Like the app: locking the Mac locks Safari's Plaintext too.
        DistributedNotificationCenter.default().addObserver(forName: .init("com.apple.screenIsLocked"), object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { Vaults.shared.core.lock(endSessions: false) }
        }
        for name in [NSWorkspace.willSleepNotification, NSWorkspace.sessionDidResignActiveNotification] {
            NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { Vaults.shared.core.lock(endSessions: false) }
            }
        }
    }

    /// The app's auto-lock time; "immediately" still allows the popup a minute.
    private var lockAfter: TimeInterval {
        let m = AppGroup.defaults.object(forKey: "autoLockMinutes") as? Int ?? 10
        if m < 0 { return .infinity } // only when the Mac locks
        return TimeInterval(max(m, 1) * 60)
    }

    /// Names the popup's `explain` knows.
    static func name(_ e: Error) -> String {
        switch e as? PlaintextError {
        case .Locked: return "locked"
        case .Network: return "network"
        case .SignedOut: return "signed_out"
        case .NotFound: return "not_found"
        // Not "refused": the popup reads that as the app having kept the login (the Windows app on a 507), and this
        // extension keeps nothing, so Save stays on to try again.
        case .Server: return "server"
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
                if let problem = await AppGroup.unlock(core, reason: t("unlock Plaintext in Safari")) { throw Refused(problem) }
                // Opened from the copies; the next list has what the server has.
                signedOut.subtract(core.accounts().map(\.id))
                Task { signedOut.formUnion(await AppGroup.catchUp(core)) }
            }
            lastUse = Date()
            return core.accounts().map { ["key": $0.id, "ok": true] }
        case "lock":
            core.lock(endSessions: false)
            return true
        case "generate": return Answers.generate(msg["recipe"] as? [String: Any] ?? [:])
        case "newItemId":
            let id = newItemId()
            issued.insert(id)
            return id
        // A built-in logo (lib/ui.js): nothing secret, so locked too, and not counted as use.
        case "brandTile": return Answers.brandTile(msg)
        case "totp": return Answers.totp(msg["spec"] as? String ?? "")
        // Signing in on pages (extension/lib/auto.js): the app's two settings, both on unless turned off,
        // and the sites the list stays off.
        case "autofill":
            return ["auto": AppGroup.defaults.object(forKey: AppGroup.signInAutomatically) as? Bool ?? true, "picker": AppGroup.defaults.object(forKey: AppGroup.offerLogins) as? Bool ?? true, "v": 2,
                    "never": AppGroup.sites(AppGroup.defaults.string(forKey: AppGroup.neverHereKey) ?? "")]
        // "Never show the list on this site", chosen in the list.
        case "neverHere":
            AppGroup.neverHere(msg["site"] as? String ?? "")
            return true
        case "copied":
            // safari.js sets an alarm for the app's time (this process doesn't live
            // that long) and then asks to clear it, unless something else was copied since.
            let seconds = AppGroup.defaults.object(forKey: "clipboardSeconds") as? Int ?? 90
            return ["count": NSPasteboard.general.changeCount, "seconds": max(seconds, 30)]
        case "copy":
            // As the app copies: this Mac only (no Universal Clipboard), and marked so clipboard managers keep no copy.
            let pb = NSPasteboard.general
            pb.prepareForNewContents(with: .currentHostOnly)
            pb.setString(msg["text"] as? String ?? "", forType: .string)
            for t in ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"] { pb.setData(Data(), forType: .init(t)) }
            let seconds = AppGroup.defaults.object(forKey: "clipboardSeconds") as? Int ?? 90
            return ["count": pb.changeCount, "seconds": max(seconds, 30)]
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
        // A page's own doing (a login step as it loads, signing in by itself) isn't the person using Plaintext.
        if msg["quiet"] as? Bool != true { lastUse = Date() }
        let str = { (k: String) in msg[k] as? String ?? "" }
        switch action {
        case "list": return Answers.list(core, accounts: AppGroup.accounts, page: msg["page"] as? String, query: str("query"))
        case "item": return Answers.item(try core.item(account: str("key"), vault: str("vault"), id: str("id")))
        case "fill":
            let f = try core.fillLogin(account: str("key"), vault: str("vault"), id: str("id"), page: str("page"))
            return ["username": f.username, "password": f.password]
        // What the popup's generator made and the person used goes into the app's history (DESIGN "Generated values").
        case "generated":
            core.recordGenerated(value: str("value"), username: msg["username"] as? Bool ?? false, site: str("page"))
            return true
        case "ownNames": return Answers.ownNames(core)
        // A login submitted (or a generated password filled) in Safari: what to offer, then saving it once the
        // person says so in the popup.
        case "saveOffer":
            guard let o = core.saveOffer(page: str("page"), username: str("username"), password: str("password")) else { return NSNull() }
            return ["key": o.account, "offer": o.offer, "username": o.username, "vault": o.vault]
        case "saveLogin":
            AppGroup.applyNewExact()
            try core.saveLogin(account: str("key"), page: str("page"), username: str("username"), password: str("password"))
            return true
        // The popup's New login: where it can go, then the login (Answers.newLogin).
        case "vaults": return Answers.vaults(core, accounts: AppGroup.accounts)
        // Under its editor's id: Save again after a lost answer edits the login that landed rather than adding a second
        // (`add_item`). Any other id (this process ended since) gets a new one, so this never changes another item.
        case "addLogin":
            let id = msg["id"] as? String ?? ""
            guard issued.contains(id) else { return ["id": try core.putItem(account: str("key"), vault: str("vault"), id: nil, item: Answers.newLogin(msg))] }
            try core.addItem(account: str("key"), vault: str("vault"), id: id, item: Answers.newLogin(msg))
            return ["id": id]
        default:
            throw Refused("Do this in the Plaintext app.")
        }
    }

    private func status() -> [String: Any] {
        let open = Set(core.accounts().map(\.id))
        // What the app's setting calls it: a Mac without Touch ID unlocks with a paired Apple Watch or its password.
        let unlock = t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])
        let accounts: [[String: Any]] = AppGroup.accounts.map { k in
            var row: [String: Any] = ["key": k.id, "server": k.server, "username": k.username, "unlocked": open.contains(k.id)]
            if signedOut.contains(k.id), !open.contains(k.id) {
                row["error"] = ["name": "signed_out", "message": t("This Mac was signed out of this account. Open Plaintext and sign in again.")]
            } else if !open.contains(k.id), !Keychain.hasSession(for: k) {
                row["error"] = ["name": "refused", "message": t("Turn on “{unlock}” in Plaintext's settings and unlock the app once to use this account here.", ["unlock": unlock])]
            }
            return row
        }
        return ["native": true, "accounts": accounts, "unlock": unlock, "newLogin": true, "newExact": AppGroup.newExact, "words": true, "usernames": true]
    }
}
