import Foundation
import LocalAuthentication
import Security

/// An account this device knows, signed in or not. Its keychain entries are
/// keyed `<username>@<host> secret-key`, `<username>@<host> session` and
/// `<username>@<host> session-ids`.
struct KnownAccount: Codable, Hashable, Identifiable {
    var id: String
    var server: String
    var username: String

    /// `vault.example.com:8443` for `https://vault.example.com:8443`.
    var host: String { server.components(separatedBy: "://").last ?? server }
    var name: String { "\(username)@\(host)" }
}

/// What unlocks an account without its password: the session token and the
/// Account Key. It sits in the keychain behind Face ID / Touch ID or the device
/// passcode. The password itself is never stored.
struct StoredSession: Codable {
    var token: String
    var accountId: Data
    var accountKey: Data

    init(_ u: UnlockData) { (token, accountId, accountKey) = (u.token, u.accountId, u.accountKey) }
    var unlock: UnlockData { UnlockData(token: token, accountId: accountId, accountKey: accountKey) }
}

enum Keychain {
    private static let service = "com.borodutch.plaintext"

    static func saveSecretKey(_ sk: String, for a: KnownAccount) {
        set(Data(sk.utf8), key: "\(a.name) secret-key", protected: false)
    }

    static func secretKey(for a: KnownAccount) -> String? {
        get("\(a.name) secret-key", context: nil).flatMap { String(data: $0, encoding: .utf8) }
    }

    /// `protected`: only after Face ID / Touch ID or the device passcode.
    @discardableResult
    static func saveSession(_ u: UnlockData, for a: KnownAccount, protected: Bool) -> Bool {
        guard let data = try? JSONEncoder().encode(StoredSession(u)) else { return false }
        return set(data, key: "\(a.name) session", protected: protected)
    }

    /// Reading with a context the user already authenticated asks nothing more,
    /// so one prompt opens every account.
    static func session(for a: KnownAccount, context: LAContext?) -> UnlockData? {
        get("\(a.name) session", context: context).flatMap { try? JSONDecoder().decode(StoredSession.self, from: $0) }?.unlock
    }

    /// This device's sessions of the account that still need ending (`AppModel.endReplaced`),
    /// newest (the current one) last. Ids aren't secret, but they stay on this device:
    /// a backup restored elsewhere mustn't end this device's sessions.
    static func sessionIds(for a: KnownAccount) -> [String] {
        get("\(a.name) session-ids", context: nil).flatMap { String(data: $0, encoding: .utf8) }?.split(separator: ",").map(String.init) ?? []
    }

    static func saveSessionIds(_ ids: [String], for a: KnownAccount) {
        set(Data(ids.joined(separator: ",").utf8), key: "\(a.name) session-ids", protected: false)
    }

    /// The Mac app's paired programs (`Bridge`), here rather than in the defaults, which any process of this user can
    /// write. Only in the data-protection keychain, never the login keychain a Debug build falls back to: a build signed
    /// otherwise would raise the login keychain's access prompt as it starts, so such a build keeps them in memory.
    /// Updated in place: deleting first would lose every pairing if the add then failed.
    static func saveBridgePaired(_ data: Data) {
        let s = SecItemUpdate(base("bridge paired") as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        guard s == errSecItemNotFound else { return }
        var q = base("bridge paired")
        q[kSecValueData as String] = data
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(q as CFDictionary, nil)
    }

    /// The paired list, and whether the keychain answered (it's there, it isn't, or this build has no data-protection
    /// keychain), in one read: a list that failed to read isn't saved over.
    static func bridgePairedRead() -> (data: Data?, ok: Bool) {
        var q = base("bridge paired")
        q[kSecReturnData as String] = true
        var out: AnyObject?
        let s = SecItemCopyMatching(q as CFDictionary, &out)
        if s == errSecSuccess { return (out as? Data, true) }
        #if DEBUG
        // Signed ad hoc, without the data-protection keychain: the list lives in memory.
        if s == errSecMissingEntitlement { return (nil, true) }
        #endif
        return (nil, s == errSecItemNotFound)
    }

    static func hasSession(for a: KnownAccount) -> Bool {
        var q = base("\(a.name) session")
        let ctx = LAContext()
        ctx.interactionNotAllowed = true
        q[kSecUseAuthenticationContext as String] = ctx
        let s = SecItemCopyMatching(q as CFDictionary, nil)
        return s == errSecSuccess || s == errSecInteractionNotAllowed || (legacy && SecItemCopyMatching(base("\(a.name) session", legacy: true) as CFDictionary, nil) == errSecSuccess)
    }

    static func forget(_ a: KnownAccount, sessionOnly: Bool = false) {
        for what in sessionOnly ? ["session"] : ["session", "secret-key", "session-ids"] {
            SecItemDelete(base("\(a.name) \(what)") as CFDictionary)
            SecItemDelete(base("\(a.name) \(what)", legacy: true) as CFDictionary)
        }
    }

    // A Debug Mac build without a signing team can't use the data-protection
    // keychain (errSecMissingEntitlement). It falls back to the login keychain,
    // where the session has no access control of its own: only the app's own
    // Touch ID prompt stands before it. Release builds are always signed, so they
    // never do.
    private static var legacy: Bool {
        get {
            #if DEBUG
            return UserDefaults.standard.bool(forKey: "keychain.legacy")
            #else
            return false
            #endif
        }
        set { UserDefaults.standard.set(newValue, forKey: "keychain.legacy") }
    }

    private static func base(_ key: String, legacy: Bool = false) -> [String: Any] {
        var q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: key]
        #if os(macOS)
        if !legacy { q[kSecUseDataProtectionKeychain as String] = true }
        #endif
        return q
    }

    @discardableResult
    private static func set(_ data: Data, key: String, protected: Bool) -> Bool {
        SecItemDelete(base(key) as CFDictionary)
        SecItemDelete(base(key, legacy: true) as CFDictionary)
        var q = base(key)
        q[kSecValueData as String] = data
        if protected {
            // Fail closed: never store a session without the presence check.
            // `.userPresence` is the `.deviceOwnerAuthentication` policy itself, so whatever
            // passes it on this device opens the item: biometrics, the password, and on a Mac
            // an Apple Watch. (`[.userPresence, .or, .companion]` is rejected with errSecParam.)
            guard let ac = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .userPresence, nil) else { return false }
            q[kSecAttrAccessControl as String] = ac
        } else {
            q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        }
        var status = SecItemAdd(q as CFDictionary, nil)
        #if os(macOS) && DEBUG
        if status == errSecMissingEntitlement {
            legacy = true
            var l = base(key, legacy: true)
            l[kSecValueData as String] = data
            status = SecItemAdd(l as CFDictionary, nil)
        }
        #endif
        return status == errSecSuccess
    }

    private static func get(_ key: String, context: LAContext?) -> Data? {
        for useLegacy in legacy ? [false, true] : [false] {
            var q = base(key, legacy: useLegacy)
            q[kSecReturnData as String] = true
            if let context { q[kSecUseAuthenticationContext as String] = context }
            var out: AnyObject?
            if SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data { return d }
        }
        return nil
    }
}

enum Biometrics {
    /// "Face ID", "Touch ID", "Optic ID", "Apple Watch" (a Mac without Touch ID), or nil when there's none.
    static var name: String? {
        let c = LAContext()
        guard c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) else { return watch ? "Apple Watch" : nil }
        switch c.biometryType {
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        case .opticID: return "Optic ID"
        default: return nil
        }
    }

    /// A paired Apple Watch can approve `.deviceOwnerAuthentication` on this Mac.
    private static var watch: Bool {
        #if os(macOS)
        if #available(macOS 15, *) { return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithCompanion, error: nil) }
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithWatch, error: nil)
        #else
        return false
        #endif
    }

    /// What unlocks when `name` is nil.
    static var fallback: String {
        #if os(macOS)
        "your Mac password"
        #else
        "your passcode"
        #endif
    }

    /// Biometrics, or the device passcode / Mac password.
    static var available: Bool { LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) }

    static var icon: String {
        switch name {
        case "Face ID": return "faceid"
        case "Optic ID": return "opticid"
        case "Apple Watch": return "applewatch"
        default: return "touchid"
        }
    }
}
