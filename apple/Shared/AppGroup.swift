import Foundation
import LocalAuthentication

/// What the app shares with its AutoFill and Safari extensions: the app group's
/// folder (this device's sealed vault copies) and settings. Sessions are shared
/// through the keychain (Keychain.swift), behind Face ID / Touch ID.
enum AppGroup {
    static let id = "group.com.borodutch.plaintext"
    /// The app's own defaults in a build without the app group.
    static let defaults = UserDefaults(suiteName: id) ?? .standard
    /// Safari's signing in on pages (Settings → Signing in), kept in `defaults` for the Safari extension: the
    /// account picker in login fields, and Sign in automatically. Both on unless turned off.
    static let offerLogins = "offerLogins"
    static let signInAutomatically = "signInAutomatically"
    /// The sites the person never wants Safari's list on, said in the list itself and undone in Settings: one a line, as
    /// `@AppStorage` keeps no arrays.
    static let neverHereKey = "neverHere"
    static func sites(_ lines: String) -> [String] { lines.split(separator: "\n").map(String.init) }
    static func neverHere(_ site: String) {
        // A host, as extension/lib/tabs.js `siteOf` makes it.
        guard !site.isEmpty, site.count <= 253, !site.contains(where: \.isWhitespace) else { return }
        let was = sites(defaults.string(forKey: neverHereKey) ?? "").filter { $0 != site }
        defaults.set((was.suffix(499) + [site]).joined(separator: "\n"), forKey: neverHereKey)
    }
    /// A new login starts with *Fill only on this subdomain* on, saved from AutoFill and Safari too. On unless turned off.
    static let newExactKey = "newExact"
    static var newExact: Bool { defaults.object(forKey: newExactKey) as? Bool ?? true }
    /// Rust makes the new logins: each process says the setting as it starts, and before it saves one.
    static func applyNewExact() { setNewLoginsExact(on: newExact) }

    /// The shared container when it's available, else this app's own Application Support.
    static func dataDirectory() -> URL {
        let fm = FileManager.default
        // A build without the app-group entitlement gets a group path it can't write to.
        #if DEBUG && os(macOS)
        // An unsandboxed Debug build (apple/mac-store-shots.sh) stays out of the release app's group container.
        let group = ProcessInfo.processInfo.environment["APP_SANDBOX_CONTAINER_ID"] == nil ? nil : fm.containerURL(forSecurityApplicationGroupIdentifier: id)
        #else
        let group = fm.containerURL(forSecurityApplicationGroupIdentifier: id)
        #endif
        for base in [group, fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first] {
            guard var dir = base?.appendingPathComponent("Plaintext", isDirectory: true) else { continue }
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
            guard fm.isWritableFile(atPath: dir.path) else { continue }
            // The sealed vault copies and trust tokens stay on this device: never in a device, iCloud or Time
            // Machine backup (DESIGN "Trusted devices").
            var v = URLResourceValues()
            v.isExcludedFromBackup = true
            try? dir.setResourceValues(v)
            return dir
        }
        return fm.temporaryDirectory
    }

    /// Accounts on this device (signed in, locked or needing their password).
    static var accounts: [KnownAccount] {
        get { defaults.data(forKey: "accounts").flatMap { try? JSONDecoder().decode([KnownAccount].self, from: $0) } ?? [] }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: "accounts") }
    }

    /// Open every account whose session the keychain keeps, after one Face ID /
    /// Touch ID / Apple Watch (or passcode) check, from this device's copies (no network: then
    /// `catchUp`). Returns what to tell the person when nothing opened.
    static func unlock(_ core: PlaintextApp, reason: String) async -> String? {
        let known = accounts
        guard !known.isEmpty else { return t("Open Plaintext and sign in first.") }
        guard known.contains(where: Keychain.hasSession) else {
            return t("Turn on “{unlock}” in Plaintext's settings, then unlock Plaintext once.", ["unlock": t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])])
        }
        let ctx = LAContext()
        do {
            try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
        } catch {
            return t("Plaintext stays locked.")
        }
        for k in known {
            guard let u = Keychain.session(for: k, context: ctx) else { continue }
            _ = try? core.openLocal(server: k.server, unlock: u)
        }
        return core.isUnlocked() ? nil : t("Plaintext couldn't open your vaults here. Open the app and unlock it once.")
    }

    /// Catch every open account up with the server, in memory, all at once, so
    /// what another extension run saved (a passkey, a sign count) is here too.
    /// An account whose session the server ended is closed, and its session
    /// leaves the keychain, as the app does (the app shares it), unless the app
    /// stored a newer one meanwhile. Returns the accounts signed out.
    @discardableResult
    static func catchUp(_ core: PlaintextApp) async -> [String] {
        await withTaskGroup(of: String?.self) { g in
            for a in core.accounts() {
                g.addTask {
                    // The app records each session last (`AppModel.remember`, `endReplaced`),
                    // even one not stored yet: then a dead one stays here until the app's next resume.
                    let opened = (try? core.unlockData(account: a.id)).map { sessionId(token: $0.token) }
                    do {
                        try core.sync(account: a.id)
                    } catch PlaintextError.SignedOut {
                        core.forget(account: a.id)
                        // Not a session the app stored since, by signing in again: then
                        // the next unlock opens that one, and nothing was signed out.
                        guard let k = accounts.first(where: { $0.id == a.id }), opened != nil, Keychain.sessionIds(for: k).last == opened else { return nil }
                        Keychain.forget(k, sessionOnly: true)
                        return a.id
                    } catch {}
                    return nil
                }
            }
            return await g.reduce(into: []) { if let id = $1 { $0.append(id) } }
        }
    }
}
