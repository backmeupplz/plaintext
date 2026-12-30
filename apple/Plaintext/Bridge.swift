#if os(macOS)
import AppKit
import Carbon.HIToolbox
import CryptoKit
import Darwin
import LocalAuthentication
import SwiftUI

/// The other programs on this Mac that use the app's vaults (DESIGN "Unlocking through the desktop app"): Chrome,
/// Firefox, Edge, Brave and other browsers' extension through `plaintext-native-host` (host/, in Contents/MacOS),
/// which a browser starts through native messaging, and the CLI. Both reach the app over a socket in the app group's
/// container, the one folder this sandboxed app, its sandboxed host and the CLI all reach, and only this user's
/// processes may talk to it. A port of linux/src/native.rs (itself one of windows/Core/Clients.cs).
///
/// Each program pairs once, both sides showing the same code, and every message then carries its pairing secret; an
/// unpaired program gets nothing but a pairing prompt. A paired browser is unlocked whenever the app is (pairing it
/// was the person's say-so, and the app's own unlock is Touch ID or the password), with no prompt of its own; it only asks the
/// questions Safari's handler answers (status, list, fill, item, totp, generate), with the same shapes, so no key or
/// token reaches the browser. The CLI only asks for the app's session of one account, with a prompt every time.
@MainActor
final class Bridge: ObservableObject {
    static let shared = Bridge()
    /// The extension's ids: Chrome's first comes from the `key` extension/package.py pins, its second is the Chrome
    /// Web Store's, its third Edge Add-ons', its fourth Opera add-ons', and Firefox's is its gecko id.
    nonisolated static let chromeOrigins = ["chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/", "chrome-extension://gnnkojaoiihmpgkdnoakmeoiolfecnho/", "chrome-extension://iifgpbmpdfbmkfomjldgpdnhejollefe/", "chrome-extension://hkhblccfbkjfhlmcdpkcdabggjnejhfd/"]
    nonisolated static let firefoxId = "plaintext@getplaintext.org"
    nonisolated static let hostName = "com.borodutch.plaintext"
    /// The Team ID-prefixed app group: a browser starts the host directly, outside this app, and a bare executable
    /// can't carry the provisioning profile an iOS-style `group.` id needs on the Mac.
    nonisolated static let group = "ACWP4F58HZ.com.borodutch.plaintext"
    nonisolated static let maxAsk = 64 * 1024
    nonisolated static let maxReply = 1024 * 1024
    /// How long a question waits for the person to unlock the app or answer a prompt.
    nonisolated static let wait: TimeInterval = 120
    /// How long after the person left the app without unlocking it a question stops waiting.
    nonisolated static let leaves: TimeInterval = 3

    @Published private(set) var paired: [PairedClient] = []
    private weak var model: AppModel?
    /// One prompt at a time.
    private(set) var asking = false
    /// The keychain answered for the paired list; until it does, requests are refused and nothing is saved over it.
    private var pairedRead = false
    /// Pairings whose prompt is up, by id: the person's answer, which `pairWait` waits for.
    private var pending: [String: Task<Void, Never>] = [:]
    /// The prompts, replaced in tests.
    var prompts: BridgePrompts = SystemPrompts()
    private var listener: BridgeListener?

    private init() {
        // Earlier versions kept the list in the defaults, where any process of this user could add to it: those
        // pairings are dropped, and the programs pair again.
        UserDefaults.standard.removeObject(forKey: "bridgePaired")
        readPaired()
    }

    private func readPaired() {
        let (data, ok) = Keychain.bridgePairedRead()
        guard ok else { return }
        pairedRead = true
        paired = data.flatMap { try? JSONDecoder().decode([PairedClient].self, from: $0) } ?? []
    }

    /// Where the app listens: the app group's container. Debug builds (signed ad hoc, without the group) only
    /// listen where `PLAINTEXT_APP_SOCKET` says, so they never take the installed app's place.
    static func socketPath() -> String? {
        #if DEBUG
        return ProcessInfo.processInfo.environment["PLAINTEXT_APP_SOCKET"].flatMap { $0.hasPrefix("/") ? $0 : nil }
        #else
        return FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)?.appendingPathComponent("native.sock").path
        #endif
    }

    /// Answer the host and the CLI for as long as the app runs.
    func start(_ model: AppModel) {
        self.model = model // the SSH agent's questions need it too, wherever this listens
        guard listener == nil, let path = Bridge.socketPath() else { return }
        listener = BridgeListener.open(path: path) { [weak self] msg in await self?.reply(to: msg) ?? Data() }
        if listener != nil { Manifests.install() }
    }

    /// Stop answering (tests).
    func stop() {
        listener?.close()
        listener = nil
    }

    // MARK: Answering

    struct Fail: Error {
        let name: String
        let text: String
        init(_ name: String, _ text: String) { (self.name, self.text) = (name, text) }
        static let unpaired = Fail("unpaired", "This isn't paired with the Plaintext app. Pair it again.")
        static let refused = Fail("refused", "Do this in the Plaintext app.")
        static let lockedMeanwhile = Fail("locked", "Plaintext locked meanwhile. Try again.")
    }

    /// One framed question's answer, framed.
    func reply(to body: Data) async -> Data {
        let msg = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
        let out: [String: Any]
        do {
            out = ["ok": try await answer(msg)]
        } catch let f as Fail {
            out = Bridge.error(f.name, f.text)
        } catch {
            // The core's English: the CLI stays English, and the extension translates by looking the English up.
            out = Bridge.error(Bridge.errorName(error), (error as? PlaintextError)?.message ?? error.localizedDescription)
        }
        return Bridge.frame(out)
    }

    static func error(_ name: String, _ text: String) -> [String: Any] { ["error": ["name": name, "message": text]] }

    static func errorName(_ e: Error) -> String {
        switch e as? PlaintextError {
        case .Locked: return "locked"
        case .Network: return "network"
        case .SignedOut: return "signed_out"
        case .NotFound: return "not_found"
        default: return "refused"
        }
    }

    /// A native-endian u32 length, then the JSON; one too big for the browser is refused instead.
    static func frame(_ reply: [String: Any]) -> Data {
        // An object JSON can't hold raises instead of throwing: never let one crash the app.
        var body = JSONSerialization.isValidJSONObject(reply) ? (try? JSONSerialization.data(withJSONObject: reply)) ?? Data() : Data()
        if body.isEmpty { body = (try? JSONSerialization.data(withJSONObject: error("refused", "Plaintext couldn't answer that."))) ?? Data() }
        if body.count > maxReply - 4 {
            body = (try? JSONSerialization.data(withJSONObject: error("refused", "That's too big to send to the browser. Open it in the Plaintext app."))) ?? Data()
        }
        var len = UInt32(body.count)
        return Data(bytes: &len, count: 4) + body
    }

    var appUnlocked: Bool {
        guard let m = model else { return false }
        // Overdue (with its window closed, the idle timer may have napped): it locks now instead of filling.
        Activity.check()
        return !m.locked && !m.onboarding && !m.known.isEmpty
    }

    var lockGen: Int { model?.lockGen ?? -1 }

    /// A paired browser reads the vaults whenever the app is unlocked. It used to need a prompt of its own after the
    /// app's unlock (Touch ID again, right after the one that unlocked the app); but that guarded nothing the pairing
    /// doesn't: between that prompt and the app's next lock its secret alone was enough anyway (DESIGN "What it guarantees").
    private func isOpen(_ p: PairedClient) -> Bool { !p.cli && appUnlocked }

    /// Still paired as it was when it asked: not removed, nor paired again under its id, while it waited.
    private func still(_ p: PairedClient) throws {
        guard paired.contains(p) else { throw Fail.unpaired }
    }

    func answer(_ msg: [String: Any]) async throws -> Any {
        let str = { (k: String) in msg[k] as? String ?? "" }
        let client = msg["client"] as? [String: Any] ?? [:]
        let (id, secret) = (client["id"] as? String ?? "", client["secret"] as? String ?? "")
        let action = str("action")
        // The keychain didn't answer at start (or since): read again, and refuse until it does, rather than tell a
        // paired program it's unpaired, which makes it forget its side.
        if !pairedRead { readPaired() }
        guard pairedRead else { throw Fail("locked", "Plaintext can't read its paired programs right now. Try again.") }
        switch action {
        case "pairStart": return try await pairStart(name: str("name"), id: id, secret: secret, cli: str("kind") == "cli")
        case "pairWait":
            await pending[id]?.value
            guard Bridge.find(paired, id: id, secret: secret) != nil else { throw Fail("refused", "Plaintext didn't pair with it.") }
            return true
        // Clients from before pairStart, whose code came from their own secret alone: another program that saw the
        // code could make up a secret with the same one.
        case "pair": throw Fail("refused", "This version can't pair with the Plaintext app. Update it, then pair again.")
        default: break
        }
        // Nothing, not even which accounts are here, for a program that isn't paired.
        guard let p = Bridge.find(paired, id: id, secret: secret) else { throw Fail.unpaired }
        switch action {
        case "status": return status(p)
        // A browser's secret sits in its profile: it never gets a session, and the CLI never reads items.
        case "unlock" where !p.cli: return try await unlock(p)
        // The popup's Lock: a browser is unlocked whenever the app is, so locking it locks the app. (The CLI keeps the
        // session it was lent, and forgets it on its own.)
        case "lock":
            if !p.cli && appUnlocked { model?.lock() }
            return true
        case "unpair":
            remove(p.id)
            return true
        case "session" where p.cli: return try await session(p, server: str("server"), username: str("username"))
        // The popup's Open Plaintext.
        case "open":
            await Bridge.showApp()
            return true
        case "generate": return Answers.generate(msg["recipe"] as? [String: Any] ?? [:])
        case "totp": return Answers.totp(str("spec"))
        // The browser copies, and clears what it copied after this time, as another app's clipboard isn't the app's to clear.
        case "copied": return ["count": 0, "seconds": Prefs.clipboard]
        case "clearClipboard": return false
        default: break
        }
        // Everything below reads the vaults, off the main thread. None of it counts as activity: a program could
        // otherwise keep the app from locking itself.
        guard !p.cli else { throw Fail.refused }
        guard isOpen(p), let model else { throw Fail("locked", "Unlock Plaintext first.") }
        let (key, vault, item, page) = (str("key"), str("vault"), str("id"), str("page"))
        let known = model.known
        let out: Any
        switch action {
        case "list":
            let (pageArg, query) = (msg["page"] as? String, str("query"))
            out = try await model.call { Answers.list($0, accounts: known, page: pageArg, query: query) }
        case "item": out = try await model.call { Answers.item(try $0.item(account: key, vault: vault, id: item)) }
        case "fill":
            let f = try await model.call { try $0.fillLogin(account: key, vault: vault, id: item, page: page) }
            out = ["username": f.username, "password": f.password]
        // What the popup's generator made and the person used: the app keeps the history (DESIGN "Generated values").
        case "generated":
            let (value, username) = (str("value"), msg["username"] as? Bool ?? false)
            try await model.call { $0.recordGenerated(value: value, username: username, site: page) }
            out = true
        case "ownNames": out = try await model.call { Answers.ownNames($0) }
        // A login submitted (or a generated password filled) in the browser: what to offer, then saving it once
        // the person says so in the popup.
        case "saveOffer":
            let (u, pw) = (str("username"), str("password"))
            if let o = try await model.call({ $0.saveOffer(page: page, username: u, password: pw) }) {
                out = ["key": o.account, "offer": o.offer, "username": o.username, "vault": o.vault]
            } else {
                out = NSNull()
            }
        case "saveLogin":
            let (u, pw) = (str("username"), str("password"))
            try await model.call { try $0.saveLogin(account: key, page: page, username: u, password: pw) }
            out = true
        // The popup's New login: where it can go, then the login (Answers.newLogin).
        case "vaults": out = try await model.call { Answers.vaults($0, accounts: known) }
        case "addLogin":
            let login = Answers.newLogin(msg)
            // Saved: said even if the app locked meanwhile (only the id goes out), or a Save again would add it twice.
            return ["id": try await model.call { try $0.putItem(account: key, vault: vault, id: nil, item: login) }]
        default: throw Fail.refused
        }
        // Locked or removed while it read: nothing goes out.
        try still(p)
        guard isOpen(p) else { throw Fail.lockedMeanwhile }
        return out
    }

    /// Ask the person whether to pair, showing a code made with a nonce the app picks only now that the program's
    /// secret is here (DESIGN "Pairing"); answers with the nonce, so the program can show the code too, while the
    /// prompt stays up.
    private func pairStart(name: String, id: String, secret: String, cli: Bool) async throws -> Any {
        guard Bridge.hex(id, bytes: 16), Bridge.hex(secret, bytes: 32) else { throw Fail("refused", "That pairing request is malformed.") }
        let name = Bridge.cleanName(name, cli: cli)
        try await turn()
        var n = [UInt8](repeating: 0, count: 16)
        guard SecRandomCopyBytes(kSecRandomDefault, n.count, &n) == errSecSuccess else {
            asking = false
            throw Fail("refused", "Plaintext couldn't start pairing. Try again.")
        }
        let nonce = Bridge.hexString(Data(n))
        let (gen, code, hash) = (lockGen, Bridge.code(secret, nonce: nonce), Bridge.hash(secret))
        pending[id] = Task {
            defer {
                asking = false
                if NSApp.isActive { model?.external = false } // kept while asking (Main's Guard)
            }
            if await prompts.pair(name: name, code: code, valid: { [weak self] in self?.lockGen == gen }) {
                paired.removeAll { $0.id == id }
                paired.append(PairedClient(id: id, name: name, hash: hash, added: UInt64(Date().timeIntervalSince1970), cli: cli))
                save()
            }
            pending[id] = nil
        }
        return ["nonce": nonce]
    }

    private func status(_ p: PairedClient) -> [String: Any] {
        let open = isOpen(p)
        let accounts: [[String: Any]] = (model?.known ?? []).map { k in
            ["key": k.id, "server": k.server, "username": k.username, "unlocked": open && model?.account(k.id) != nil]
        }
        // `newLogin` and `words`: this app adds logins and makes passphrases for the popup (an older one doesn't).
        // `newExact`: how its New login starts *Fill only on this subdomain*.
        return ["native": true, "accounts": accounts, "unlock": "Unlock with Plaintext", "version": Upgrade.version, "newLogin": true, "newExact": AppGroup.newExact, "words": true, "usernames": true]
    }

    /// The app unlocked, after asking the person to if it's locked; the lock generation it's unlocked in. Ends early once
    /// they leave the app without unlocking it (the prompt cancelled, or back in the browser): the browser or terminal
    /// isn't kept waiting for nothing. A security key's approval page takes them away for a while, though.
    func waitUnlocked() async throws -> Int {
        if !appUnlocked, let model {
            Task { await prompts.unlock(model) }
            let until = Date().addingTimeInterval(Bridge.wait)
            var (came, left) = (false, Date?.none)
            while !appUnlocked && Date() < until {
                if prompts.inFront || model.unlocking || model.authenticating || model.ownerCheckActive || model.external || model.keyPage != nil {
                    (came, left) = (true, nil)
                } else if came {
                    // A few seconds: a password they typed may still be opening the vaults.
                    if let left, Date().timeIntervalSince(left) > Bridge.leaves { break }
                    left = left ?? Date()
                }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        guard appUnlocked else { throw Fail("locked", "Unlock Plaintext in its window, then try again.") }
        return lockGen
    }

    /// Wait for any other prompt to close, up to `wait`; the caller clears `asking` when done.
    private func turn() async throws {
        let until = Date().addingTimeInterval(Bridge.wait)
        while asking {
            guard Date() < until else { throw Fail("refused", "Plaintext is asking about something else. Answer it there, then try again.") }
            try? await Task.sleep(for: .milliseconds(250))
        }
        asking = true
    }

    /// "Immediately" locks the app as soon as the browser or the terminal comes to the front.
    private var locksAtOnce: Bool { UserDefaults.standard.integer(forKey: Prefs.autoLockMinutes) == 0 }

    /// Ask the person with the system's prompt, unless `done` already holds once it's this question's turn; then
    /// check the app hasn't locked meanwhile. Without `front`, over whatever app the person is in.
    func allowed(_ reason: String, gen: Int, front: Bool = true, done: () -> Bool = { false }) async throws {
        try await turn()
        defer { asking = false }
        guard appUnlocked, lockGen == gen else { throw Fail.lockedMeanwhile }
        if !done() {
            // The system's prompt may take the app out of the front: that isn't leaving it ("Immediately" mustn't lock).
            // Restored, not cleared: a security key's approval page may have set it too (while the app is still away).
            let wasExternal = model?.external ?? false
            model?.external = true
            let ok = await prompts.allow(reason: reason, front: front, valid: { [weak self] in self?.appUnlocked == true && self?.lockGen == gen })
            model?.external = wasExternal && !NSApp.isActive
            guard ok else {
                let fail = appUnlocked && lockGen == gen ? Fail("refused", "Plaintext didn't allow it.") : Fail.lockedMeanwhile
                lockIfLeft()
                throw fail
            }
        }
        guard appUnlocked, lockGen == gen else { throw Fail.lockedMeanwhile }
    }

    /// With "Immediately", a prompt that ends with the app left for another app locks it, as leaving would have
    /// (`external` kept it open meanwhile); not while a security key's approval page has the app away.
    func lockIfLeft() {
        if locksAtOnce && appUnlocked && !NSApp.isActive && model?.external != true { model?.lock() }
    }

    private func unlock(_ p: PairedClient) async throws -> Any {
        if !isOpen(p) {
            if locksAtOnce {
                throw Fail("refused", "Plaintext locks as soon as you switch to another app. Choose another Auto-lock time in Plaintext's Settings to use it from \(p.name).")
            }
            // With the app locked, its window comes up and the person unlocks it there, which unlocks the browser too;
            // then it steps aside, so they're back in the browser.
            let wasLocked = !appUnlocked
            let hidden = !NSApp.windows.contains { $0.canBecomeMain && $0.isVisible }
            _ = try await waitUnlocked()
            if wasLocked, UserDefaults.standard.bool(forKey: Prefs.stepAside) { MainWindow.stepAside(hide: hidden) }
            try still(p)
        }
        return (model?.accounts ?? []).map { ["key": $0.id, "ok": true] }
    }

    /// The app's own session of one open account (token and Account Key), after a prompt every time.
    private func session(_ p: PairedClient, server: String, username: String) async throws -> Any {
        let norm = { (s: String) in s.trimmingCharacters(in: .whitespaces).lowercased().replacingOccurrences(of: "/+$", with: "", options: .regularExpression) }
        let matching = { [weak self] in self?.model?.known.first { norm($0.server) == norm(server) && $0.username == username } }
        let host = (server.components(separatedBy: "://").last ?? server).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard matching() != nil else { throw Fail("not_found", "The Plaintext app isn't signed in to \(username) on \(host).") }
        // A lock ends the sessions it hands out unless Touch ID keeps them, so "Immediately" would end this one at once.
        if locksAtOnce && !(UserDefaults.standard.bool(forKey: Prefs.biometrics) && Biometrics.available) {
            throw Fail("refused", "Plaintext locks as soon as you switch to another app. Choose another Auto-lock time in Plaintext's Settings, or turn on “Unlock with \(Biometrics.name ?? "your Mac password")”, to unlock the CLI from it.")
        }
        let gen = try await waitUnlocked()
        guard let k = matching(), model?.account(k.id) != nil else {
            throw Fail("locked", "\(username) on \(host) is locked in Plaintext. Unlock it there, then try again.")
        }
        try await allowed(t("let {name} unlock {account} for 12 hours", ["name": p.name, "account": k.name]), gen: gen)
        // Locks once the answer is built (Touch ID, which "Immediately" needs here, keeps the session handed out).
        defer { lockIfLeft() }
        try still(p)
        guard let model else { throw Fail.lockedMeanwhile }
        let u = try await model.call { try $0.unlockData(account: k.id) }
        try still(p)
        guard appUnlocked, lockGen == gen else { throw Fail.lockedMeanwhile }
        return ["token": u.token, "account_id": Bridge.hexString(u.accountId), "account_key": Bridge.hexString(u.accountKey)]
    }

    /// Settings' Remove: the program gets nothing from now on, and pairs again to come back.
    func remove(_ id: String) {
        paired.removeAll { $0.id == id }
        save()
    }

    private func save() {
        guard pairedRead else { return }
        if let data = try? JSONEncoder().encode(paired) { Keychain.saveBridgePaired(data) }
    }

    /// The app's window to the front; a reopen event makes one when none is open. Returns once it's there (two seconds
    /// at most), so what asks next isn't covered by it. While another app's password field has the keyboard (secure input:
    /// the very field a browser wants filled), macOS lets only an app that has secure input on come in front of it, and
    /// would leave this one's window behind the browser's with nobody the wiser (#1940).
    static func showApp() async {
        let secure = !NSApp.isActive && IsSecureEventInputEnabled()
        var opened = false
        if secure { EnableSecureEventInput() }
        defer { if secure { DisableSecureEventInput() } }
        NSApp.activate(ignoringOtherApps: true)
        if let w = NSApp.windows.first(where: { $0.canBecomeMain && $0.isVisible }) {
            w.makeKeyAndOrderFront(nil)
            w.orderFrontRegardless() // on top even if macOS still keeps the browser in front
        } else if !MainWindow.fromDock() {
            Upgrade.openSelf()
            opened = true
        }
        // The app or its prompt. (`isActive` alone comes too early: with its only window in the Dock, the app isn't in
        // front before that's back.)
        func up() -> Bool {
            let front = NSWorkspace.shared.frontmostApplication
            return (NSApp.isActive && front == .current || front?.bundleIdentifier == systemPrompt) && NSApp.windows.contains { $0.canBecomeMain && $0.isVisible }
        }
        let start = Date()
        while !up() && Date().timeIntervalSince(start) < 2 {
            try? await Task.sleep(for: .milliseconds(20))
            // An app that was kept from the front as it was launched can't bring itself there; the system can.
            if !opened && !up() && !NSApp.isActive && Date().timeIntervalSince(start) > 0.2 {
                Upgrade.openSelf()
                opened = true
            }
        }
    }

    /// What draws the system's Touch ID and password prompt.
    private static let systemPrompt = "com.apple.LocalAuthentication.UIAgent"

    /// The keyboard to the system's unlock prompt, for its first two seconds: macOS doesn't let the prompt take it from a
    /// password field (the lock screen's, or the browser's this app just came in front of), and this app's window coming
    /// up a moment later takes it back. What's typed for the prompt would go elsewhere.
    static func keyboardToPrompt(while asking: () -> Bool = { true }) async {
        let until = Date().addingTimeInterval(2)
        while Date() < until {
            try? await Task.sleep(for: .milliseconds(50))
            if Task.isCancelled || !asking() { return }
            // Not before it's on screen: an app without a window gives way to the browser again.
            guard NSApp.isActive, let prompt = NSRunningApplication.runningApplications(withBundleIdentifier: systemPrompt).first,
                  MainWindow.onScreen().contains(prompt.processIdentifier) else { continue }
            NSApp.keyWindow?.makeFirstResponder(nil)
            prompt.activate(from: .current)
        }
    }

    // MARK: Pairing

    /// The 8 digits both sides show while pairing: the first 32 bits of the SHA-256 of the secret and then the app's
    /// nonce, as cli/src/app.rs makes them.
    static func code(_ secret: String, nonce: String) -> String {
        let h = Array(SHA256.hash(data: Data((secret + nonce).utf8)))
        let n = (UInt32(h[0]) << 24 | UInt32(h[1]) << 16 | UInt32(h[2]) << 8 | UInt32(h[3])) % 100_000_000
        return String(format: "%04u %04u", n / 10_000, n % 10_000)
    }

    static func hash(_ secret: String) -> String { hexString(Data(SHA256.hash(data: Data(secret.utf8)))) }

    static func hexString(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }

    static func hex(_ s: String, bytes: Int) -> Bool { s.utf8.count == bytes * 2 && s.utf8.allSatisfy { ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) || ($0 >= 65 && $0 <= 70) } }

    /// The pairing these say they are; the hashes compared in constant time.
    static func find(_ list: [PairedClient], id: String, secret: String) -> PairedClient? {
        guard hex(id, bytes: 16), hex(secret, bytes: 32), let p = list.first(where: { $0.id == id }) else { return nil }
        let (a, b) = (Array(p.hash.utf8), Array(hash(secret).utf8))
        guard a.count == b.count else { return nil }
        return zip(a, b).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0 ? p : nil
    }

    /// Shown in the app's prompts: one short line of printable text. A CLI pairing gets sessions, so it can't call
    /// itself "Chrome" in them.
    static func cleanName(_ name: String, cli: Bool) -> String {
        if cli { return "Plaintext CLI" }
        let n = String(String.UnicodeScalarView(name.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) })).trimmingCharacters(in: .whitespaces)
        return n.isEmpty ? "A program on this computer" : String(n.prefix(40))
    }
}

/// A program paired with the app; the secret itself is never kept, only its SHA-256.
struct PairedClient: Codable, Equatable, Identifiable {
    var id: String
    var name: String
    var hash: String
    var added: UInt64
    var cli: Bool
}

/// What the bridge asks the person.
@MainActor
protocol BridgePrompts {
    /// Pair with `name` showing `code`? Closes as a no once `valid` turns false or after `Bridge.wait`.
    func pair(name: String, code: String, valid: @escaping () -> Bool) async -> Bool
    /// The system's prompt (Touch ID, an Apple Watch or the Mac's password) to `reason`, with the app's window up first if `front`.
    func allow(reason: String, front: Bool, valid: @escaping () -> Bool) async -> Bool
    /// The app's window up, and the system's prompt to unlock it with when it can; returns once that is answered.
    func unlock(_ model: AppModel) async
    /// The person is in the app.
    var inFront: Bool { get }
}

@MainActor
struct SystemPrompts: BridgePrompts {
    func pair(name: String, code: String, valid: @escaping () -> Bool) async -> Bool {
        await PromptWindow().run(
            message: t("Pair {name} with Plaintext?", ["name": name]),
            detail: t("Pair only if {name} shows the same code:\n\n{code}\n\nOnce paired, it can ask Plaintext to unlock, and Plaintext asks you each time.", ["name": name, "code": code]),
            ok: t("Pair"), cancel: t("Don't Pair"), valid: valid)
    }

    var inFront: Bool { NSApp.isActive }

    /// The lock screen asks by itself only once, and it may have been on screen, unanswered, for hours.
    func unlock(_ model: AppModel) async {
        await Bridge.showApp()
        // Already asking (since the app started or locked, or the owner's check of the lock screen's sign-in): this window
        // mustn't keep the keyboard from that prompt.
        if model.unlocking || model.authenticating { return await Bridge.keyboardToPrompt { model.authenticating } }
        // Not over the lock screen's own sign-in, which its owner's check allowed.
        if !model.onboarding && !model.ownerCheckActive && model.keyPage == nil { await model.unlockWithBiometrics() }
    }

    func allow(reason: String, front: Bool, valid: @escaping () -> Bool) async -> Bool {
        if front { await Bridge.showApp() }
        let ctx = LAContext()
        let watch = Task { @MainActor in
            let until = Date().addingTimeInterval(Bridge.wait)
            while !Task.isCancelled, valid(), Date() < until { try? await Task.sleep(for: .milliseconds(250)) }
            if !Task.isCancelled { ctx.invalidate() }
        }
        let keyboard = Task { await Bridge.keyboardToPrompt() }
        defer { watch.cancel(); keyboard.cancel() }
        do {
            return try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
        } catch {
            return false
        }
    }
}

/// An alert of its own, not a sheet on the main window (which may be closed): no button answers Return, so a
/// keystroke meant for something else can't pair.
@MainActor
final class PromptWindow: NSObject {
    /// How many are on screen: the lock screen's Touch ID stays off them (`UnlockView.ask`).
    static private(set) var open = 0
    private var answer: CheckedContinuation<Bool, Never>?

    func run(message: String, detail: String, ok: String, cancel: String, valid: @escaping () -> Bool) async -> Bool {
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = detail
        alert.icon = NSApp.applicationIconImage
        let yes = alert.addButton(withTitle: ok)
        let no = alert.addButton(withTitle: cancel)
        yes.keyEquivalent = ""
        no.keyEquivalent = "\u{1b}"
        (yes.target, yes.action) = (self, #selector(chose(_:)))
        (no.target, no.action) = (self, #selector(chose(_:)))
        yes.tag = 1
        alert.layout()
        let w = alert.window
        w.level = .floating
        w.sharingType = .none
        Self.open += 1
        defer { Self.open -= 1 }
        await Bridge.showApp()
        w.center()
        w.makeKeyAndOrderFront(nil)
        let watch = Task { @MainActor [weak self] in
            let until = Date().addingTimeInterval(Bridge.wait)
            while !Task.isCancelled, valid(), Date() < until { try? await Task.sleep(for: .milliseconds(250)) }
            self?.finish(false)
        }
        let r = await withCheckedContinuation { answer = $0 }
        watch.cancel()
        w.orderOut(nil)
        return r
    }

    @objc private func chose(_ b: NSButton) { finish(b.tag == 1) }

    private func finish(_ r: Bool) {
        answer?.resume(returning: r)
        answer = nil
    }
}

/// The socket: 0600, answering only this user's processes, at most 32 connections at once, each closed after 5
/// minutes of saying nothing (or not reading its answer). Questions on one connection are answered one at a time.
final class BridgeListener: @unchecked Sendable {
    static let maxConnections = 32
    static let idle: Int = 300
    private let fd: Int32
    private let path: String
    private let lock = NSLock()
    private var connections = 0
    private var closed = false

    private init(fd: Int32, path: String) { (self.fd, self.path) = (fd, path) }

    /// Listen at `path`, unless another Plaintext answers there already (one in another session of this user, say):
    /// it keeps it. A socket left by an app that was killed is replaced.
    static func open(path: String, answer: @escaping @MainActor (Data) async -> Data) -> BridgeListener? {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else {
            NSLog("Plaintext: the socket path is too long for the browsers and the CLI to reach")
            return nil
        }
        withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: bytes + [0]) }
        if connects(&addr) {
            NSLog("Plaintext: another Plaintext app answers the browser extension and the CLI here")
            return nil
        }
        unlink(path)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        // Between bind and chmod only the container's own 0700 folder keeps others out (a umask is process-wide).
        let bound = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        guard bound == 0, chmod(path, 0o600) == 0, listen(fd, 16) == 0 else {
            NSLog("Plaintext: the browser extension and the CLI can't reach Plaintext (errno %d)", errno)
            Darwin.close(fd)
            return nil
        }
        let l = BridgeListener(fd: fd, path: path)
        Thread.detachNewThread { l.accept(answer) }
        return l
    }

    private static func connects(_ addr: inout sockaddr_un) -> Bool {
        let s = socket(AF_UNIX, SOCK_STREAM, 0)
        guard s >= 0 else { return false }
        defer { Darwin.close(s) }
        return withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } } == 0
    }

    func close() {
        lock.withLock { closed = true }
        shutdown(fd, SHUT_RDWR)
        Darwin.close(fd)
        unlink(path)
    }

    private func accept(_ answer: @escaping @MainActor (Data) async -> Data) {
        while true {
            let c = Darwin.accept(fd, nil, nil)
            if c < 0 {
                let e = errno
                // Closed: done. Anything else (out of file descriptors, say) passes: keep answering.
                if lock.withLock({ closed }) { return }
                if e != EINTR && e != ECONNABORTED { usleep(100_000) }
                continue
            }
            // Another user can't reach the container (0700); checked anyway, as root could hand out the socket.
            var (uid, gid) = (uid_t(0), gid_t(0))
            let mine = getpeereid(c, &uid, &gid) == 0 && uid == getuid()
            let room = lock.withLock {
                guard !closed, connections < BridgeListener.maxConnections else { return false }
                connections += 1
                return true
            }
            guard mine, room else {
                if room { lock.withLock { connections -= 1 } }
                Darwin.close(c)
                continue
            }
            Thread.detachNewThread { [self] in
                talk(c, answer)
                Darwin.close(c)
                lock.withLock { connections -= 1 }
            }
        }
    }

    /// One host process or CLI: questions and answers in native messaging's framing, one at a time.
    private func talk(_ c: Int32, _ answer: @escaping @MainActor (Data) async -> Data) {
        var t = timeval(tv_sec: BridgeListener.idle, tv_usec: 0)
        var one: Int32 = 1
        setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &t, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(c, SOL_SOCKET, SO_SNDTIMEO, &t, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        while let head = read(c, 4) {
            let len = Int(head.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) })
            guard len <= Bridge.maxAsk, let body = read(c, len) else { return }
            let done = DispatchSemaphore(value: 0)
            let out = Box()
            Task { @MainActor in
                out.data = await answer(body)
                done.signal()
            }
            done.wait()
            guard write(c, out.data) else { return }
        }
    }

    private final class Box: @unchecked Sendable { var data = Data() }

    private func read(_ c: Int32, _ n: Int) -> Data? {
        var buf = [UInt8](repeating: 0, count: n)
        var got = 0
        while got < n {
            let r = buf.withUnsafeMutableBytes { Darwin.read(c, $0.baseAddress! + got, n - got) }
            if r < 0 && errno == EINTR { continue }
            guard r > 0 else { return nil }
            got += r
        }
        return Data(buf)
    }

    private func write(_ c: Int32, _ d: Data) -> Bool {
        var sent = 0
        while sent < d.count {
            let r = d.withUnsafeBytes { Darwin.write(c, $0.baseAddress! + sent, d.count - sent) }
            if r < 0 && errno == EINTR { continue }
            guard r > 0 else { return false }
            sent += r
        }
        return true
    }
}

/// The browsers' native-messaging manifests, pointing at the host inside this app, in each browser's own folder
/// for this user, for browsers that have run here, and rewritten only when they'd change. The sandbox lets the app
/// write there only once the person picks ~/Library/Application Support in an Open panel (Settings → Browsers and
/// the CLI → Connect browsers): App Review refuses the temporary exception that wrote them by itself (2.4.5(i),
/// Mac 0.1.6). The store keeps the app at one path, so the manifests stay right across updates.
enum Manifests {
    /// The account's home, not the sandbox container's.
    static func realHome() -> URL? {
        guard let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir else { return nil }
        return URL(fileURLWithPath: String(cString: dir), isDirectory: true)
    }

    /// Chromium-family browsers' folders under Application Support, and Firefox's.
    static let chromium = ["Google/Chrome", "Google/Chrome Beta", "Google/Chrome Dev", "Google/Chrome Canary", "Chromium", "Microsoft Edge", "Microsoft Edge Beta",
                           "Microsoft Edge Dev", "Microsoft Edge Canary", "BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Browser-Beta", "BraveSoftware/Brave-Browser-Nightly", "Vivaldi"]

    static var host: String? { Bundle.main.url(forAuxiliaryExecutable: "plaintext-native-host")?.path }

    /// A Debug build writes them by itself, only under a test folder it's given, never over the installed app's.
    static func install() {
        #if DEBUG
        guard let root = ProcessInfo.processInfo.environment["PLAINTEXT_MANIFESTS_HOME"], let host else { return }
        write(support: URL(fileURLWithPath: root, isDirectory: true).appendingPathComponent("Library/Application Support", isDirectory: true), host: host)
        #endif
    }

    /// Asks for ~/Library/Application Support in an Open panel and writes the manifests there: how many browsers
    /// were connected, or nil when the panel was cancelled. Throws when another folder was picked.
    @MainActor
    static func connect() throws -> Int? {
        guard let home = realHome(), let host else { return nil }
        let support = home.appendingPathComponent("Library/Application Support", isDirectory: true)
        let panel = NSOpenPanel()
        panel.directoryURL = support
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = t("Connect")
        panel.message = t("Choose Application Support and click Connect, so Plaintext can tell Chrome, Firefox, Edge and Brave where it is.")
        guard panel.runModal() == .OK, let picked = panel.url else { return nil }
        guard picked.resolvingSymlinksInPath().path == support.resolvingSymlinksInPath().path else { throw ConnectError.otherFolder }
        return write(support: picked, host: host).count
    }

    enum ConnectError: LocalizedError {
        case otherFolder
        var errorDescription: String? { t("That's another folder. Choose Application Support, the one the panel opens at.") }
    }

    /// Writes into `support` (a Library/Application Support); returns the manifests written or already current.
    @discardableResult
    static func write(support: URL, host: String) -> [URL] {
        let fm = FileManager.default
        let description = "Plaintext for Mac"
        let chrome: [String: Any] = ["name": Bridge.hostName, "description": description, "path": host, "type": "stdio", "allowed_origins": Bridge.chromeOrigins]
        let firefox: [String: Any] = ["name": Bridge.hostName, "description": description, "path": host, "type": "stdio", "allowed_extensions": [Bridge.firefoxId]]
        var targets: [(URL, [String: Any])] = []
        // A browser that has run here has its folder: making NativeMessagingHosts in it (and nothing above it) tells,
        // without reading the browser's folder, which the sandbox doesn't allow.
        for b in chromium {
            let dir = support.appendingPathComponent(b).appendingPathComponent("NativeMessagingHosts")
            if mkdir(dir.path, 0o755) == 0 || errno == EEXIST { targets.append((dir, chrome)) }
        }
        // Firefox keeps its profiles in Firefox/, which the sandbox can't look at, and reads hosts from Mozilla/:
        // written whether or not Firefox is here, as one installed later finds it then.
        let mozilla = support.appendingPathComponent("Mozilla/NativeMessagingHosts")
        if (try? fm.createDirectory(at: mozilla, withIntermediateDirectories: true)) != nil { targets.append((mozilla, firefox)) }
        var done: [URL] = []
        for (dir, manifest) in targets {
            let file = dir.appendingPathComponent("\(Bridge.hostName).json")
            guard let text = try? JSONSerialization.data(withJSONObject: manifest, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else { continue }
            if (try? Data(contentsOf: file)) != text {
                do {
                    try text.write(to: file, options: .atomic)
                } catch {
                    NSLog("Plaintext: couldn't register with a browser at %@", dir.path)
                    continue
                }
            }
            done.append(file)
        }
        return done
    }
}

/// Settings → Browsers and the CLI: what's paired, and Remove.
struct PairedClientsSection: View {
    @ObservedObject private var bridge = Bridge.shared
    @AppStorage("browsersConnected") private var connected = 0
    @State private var connectError: String?

    var body: some View {
        Section {
            HStack {
                Text(connected > 0 ? t("Connected to {n} browsers", n: connected) : t("Let Chrome, Firefox, Edge and Brave find Plaintext"))
                    .foregroundStyle(Palette.fg)
                Spacer()
                Button(connected > 0 ? t("Connect Again…") : t("Connect Browsers…")) {
                    do {
                        if let n = try Manifests.connect() { connected = n; connectError = nil }
                    } catch {
                        connectError = error.localizedDescription
                    }
                }
            }
            if let connectError { Text(connectError).font(.caption).foregroundStyle(.red) }
            if bridge.paired.isEmpty {
                Text("Nothing is paired yet.").foregroundStyle(Palette.muted)
            }
            ForEach(bridge.paired) { p in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(p.name).foregroundStyle(Palette.fg)
                        Text(t("Paired {date}", ["date": Date(timeIntervalSince1970: TimeInterval(p.added)).formatted(date: .abbreviated, time: .omitted)])).font(.caption).foregroundStyle(Palette.muted)
                    }
                    Spacer()
                    Button("Remove", role: .destructive) { bridge.remove(p.id) }
                }
            }
        } header: {
            Text("Browsers and the CLI")
        } footer: {
            Text("Chrome, Firefox, Edge and Brave fill from Plaintext here once you connect them (again after installing another browser) and choose “Use the Plaintext app” in the extension's settings, and `plaintext pair` lets the CLI unlock through it. Each one pairs once, showing the same code here, and Plaintext asks you before it unlocks.")
        }
    }
}
#endif
