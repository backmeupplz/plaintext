import Foundation
import LocalAuthentication
import SwiftUI

/// A website address from an item, opened only as http(s): any other scheme a
/// vault member typed (an app's URL scheme, a file) isn't followed.
func webURL(_ s: String) -> URL? {
    guard let u = URL(string: s.contains("://") ? s : "https://\(s)"), ["http", "https"].contains(u.scheme?.lowercased()) else { return nil }
    return u
}

/// Points at one item of one account.
struct ItemRef: Hashable, Identifiable {
    var account: String
    var vault: String
    var item: String
    var id: String { "\(account)/\(vault)/\(item)" }
}

extension ItemSummary {
    var ref: ItemRef { ItemRef(account: accountId, vault: vaultId, item: id) }
    var key: String { ref.id }
}

extension VaultInfo {
    var key: String { "\(accountId)/\(id)" }
}

/// Sidebar sections (Mac and iPad) and the phone's vault picker.
enum Nav: Hashable {
    case all, favorites, archive, trash, watchtower, inbox, agents, vaults
    case vault(account: String, id: String)
    case tag(String)
}

/// An item open in the editor.
struct EditorRequest: Identifiable {
    let id = UUID()
    var account: String
    var vault: String
    /// nil for a new item.
    var item: String?
    var data: ItemData
}

enum Prefs {
    static let autoLockMinutes = "autoLockMinutes"
    static let clipboardSeconds = "clipboardSeconds"
    static let linkPage = "linkPage"
    static let biometrics = "biometrics"
    static let hideOnShare = "hideOnScreenShare"
    static let recentServers = "recentServers"
    static let breachCheck = "breachCheck"
    static let sortRecent = "sortRecent"

    static func register() {
        #if !DEBUG
        // Launch arguments (`-linkPage …`) would override these settings.
        UserDefaults.standard.removeVolatileDomain(forName: UserDefaults.argumentDomain)
        #endif
        UserDefaults.standard.register(defaults: [autoLockMinutes: 10, clipboardSeconds: 90, linkPage: defaultLinkPage(), biometrics: true, hideOnShare: true])
    }

    static var clipboard: Int { UserDefaults.standard.integer(forKey: clipboardSeconds) }

    /// The Safari extension locks and clears the clipboard on the app's times.
    static func shareWithExtensions() {
        for k in [autoLockMinutes, clipboardSeconds] { AppGroup.defaults.set(UserDefaults.standard.integer(forKey: k), forKey: k) }
    }

    /// The last account left this device: whoever sets it up next starts from the defaults.
    static func reset() {
        for k in [autoLockMinutes, clipboardSeconds, linkPage, biometrics, hideOnShare, recentServers, breachCheck, sortRecent] {
            UserDefaults.standard.removeObject(forKey: k)
        }
    }
}

@MainActor
final class AppModel: ObservableObject {
    let core: PlaintextApp

    /// Accounts on this device (signed in, locked or needing their password).
    @Published var known: [KnownAccount] { didSet { saveKnown(oldValue) } }
    @Published var accounts: [AccountInfo] = []
    @Published var locked = true {
        didSet {
            guard oldValue, !locked else { return }
            ownerGen = lockGen
            Activity.reset()
        }
    }
    @Published var unlocking = false
    /// The first account's onboarding is still on screen (Emergency Kit, biometrics)
    /// although `known` already holds the account.
    @Published var onboarding = false
    /// An account was just made or signed in and its kit or biometrics step is on screen.
    var settingUp = false
    /// Bumped when a lock cuts an added account's setup short: the lock screen's
    /// sign-in sheet closes, so nobody finishes it (and opens the app) with one tap.
    @Published private(set) var addAborted = 0

    @Published var vaults: [VaultInfo] = []
    @Published var items: [ItemSummary] = []
    @Published var tags: [String] = []
    @Published var watch: [WatchItem] = []
    @Published var inbox: [String: [InboxEntry]] = [:]
    /// Passwords found in breaches (by item key), once the check ran.
    @Published var breached: [String: UInt64] = [:]

    @Published var nav: Nav? = .all { didSet { reload() } }
    @Published var query = "" { didSet { reload() } }
    @Published var selection: String?
    @Published var focusSearch = false
    /// The search field has focus, so ⌘C copies its text, not a password.
    @Published var searching = false

    @Published var editor: EditorRequest?
    @Published var toast: Toast?
    @Published var banner: String?
    /// Server notices dismissed in this run (`dismissNotice`), as "account/notice": one the
    /// server didn't hear about (offline, say) doesn't keep coming back until the next launch.
    @Published private var dismissedNotices: Set<String> = []
    /// The first account's server notice (a change to its terms, say) the person hasn't dismissed.
    var notice: (account: AccountInfo, notice: NoticeInfo)? {
        accounts.lazy.compactMap { a in a.notice.flatMap { self.dismissedNotices.contains("\(a.id)/\($0.id)") ? nil : (a, $0) } }.first
    }
    /// A sign-in waiting for the account's security key (DESIGN "Signing in with a
    /// security key"): the server's approval page, which `KeyStepView` opens.
    @Published var keyPage: String?
    /// The app went to the browser for the approval page: leaving it then doesn't
    /// lock with auto-lock set to immediately. Cleared when the app is active again.
    var external = false
    /// Another app chose Plaintext in the system's Credential Exchange sheet: its
    /// token, kept until the import sheet is done with it (through a lock too).
    @Published var exchangeToken: UUID?
    /// The vault the banner's problem offers to leave, while that banner shows.
    @Published var bannerLeave: (text: String, account: String, vault: String)?
    /// A vault to leave, once the person confirms (`leaveDialog`).
    struct LeaveRequest {
        let account: String
        let vault: String
        let check: LeaveCheck
    }
    /// The vault whose unsent changes the banner's problem offers to drop, while that banner shows.
    @Published var bannerUnsent: (text: String, account: String, vault: String)?
    /// How many sync problems the banner has shown (`showProblems`).
    private var problemTurn = 0
    /// Changes to drop, once the person confirms (`unsentDialog`). Held here, not
    /// by the banner, which may go away first; a lock closes it, and so does a
    /// change to its vault's warning (`reload`).
    @Published var reviewing: UnsentRequest?
    /// The Mac Settings window's banner asked for `reviewing`: its dialog shows there, not on the main window.
    var reviewInSettings = false
    struct UnsentRequest {
        let account: String
        let vault: String
        let changes: UnsentChanges
        /// The vault's warning when this was asked for.
        let warning: String
    }
    @Published var syncing = false
    /// Item changes still on their way to the server (a slow one holds them up).
    @Published var saving = 0
    /// A pull to refresh asked while a sync was running: that one reports being offline.
    private var loud = false
    /// An item in Recently Deleted to delete for good, once the person confirms.
    @Published var purging: ItemSummary?
    /// The item last deleted for good (`ItemRef.id`): the phone's item screen goes back to the list.
    @Published var purged: String?
    /// Bumped by every lock: an unlock or sync that awaited across one drops its result.
    private(set) var lockGen = 0
    /// The lock generation in which the app was unlocked, or the device owner
    /// passed Face ID / Touch ID or the passcode to add an account from the lock
    /// screen. Only then may a sign-in or signup add an account: whatever opens one
    /// account opens the app's settings too.
    private var ownerGen: Int?

    struct Toast: Identifiable, Equatable {
        let id = UUID()
        var text: String
        var icon = "checkmark.circle.fill"
        var undo: (() -> Void)?
        /// A sentence to read and act on (Send feedback's), shown as long as an undo.
        var long = false
        static func == (a: Toast, b: Toast) -> Bool { a.id == b.id }
    }

    init() {
        Prefs.register()
        let dir = AppModel.dataDirectory()
        core = PlaintextApp(dir: dir.path, device: Device.name)
        known = AppGroup.accounts
        // Kept in the app's own defaults before the extensions needed them.
        if known.isEmpty, let old = UserDefaults.standard.data(forKey: "accounts"), let list = try? JSONDecoder().decode([KnownAccount].self, from: old) {
            known = list
            // `didSet` doesn't run in init: save it before the old copy goes.
            AppGroup.accounts = list
            UserDefaults.standard.removeObject(forKey: "accounts")
        }
        Guard.start(self)
        #if os(macOS)
        Bridge.shared.start(self)
        #endif
        AppModel.wipeTemporary()
    }

    /// What the system staged for Save dialogs (the Emergency Kit, attachments)
    /// lands in this app's own temporary folder: clear it at launch and on lock.
    static func wipeTemporary() {
        let fm = FileManager.default
        let tmp = fm.temporaryDirectory
        // Only a sandboxed folder of our own, and never where the vaults are kept.
        #if os(macOS)
        guard ProcessInfo.processInfo.environment["APP_SANDBOX_CONTAINER_ID"] != nil else { return }
        #endif
        guard dataDirectory().standardizedFileURL != tmp.standardizedFileURL else { return }
        for f in (try? fm.contentsOfDirectory(at: tmp, includingPropertiesForKeys: nil)) ?? [] { try? fm.removeItem(at: f) }
    }

    static func dataDirectory() -> URL { AppGroup.dataDirectory() }

    private func saveKnown(_ old: [KnownAccount]) {
        AppGroup.accounts = known
        // An account gone: its suggestions go now, even while another account is
        // locked and the list can't be replaced. Unlocking them all fills it again.
        if old.contains(where: { o in !known.contains { $0.id == o.id } }) { AutoFillStore.clear() }
    }

    /// Run a blocking Rust call off the main thread.
    nonisolated func call<T>(_ work: @escaping (PlaintextApp) throws -> T) async throws -> T {
        let core = self.core
        return try await Task.detached(priority: .userInitiated) { try work(core) }.value
    }

    /// The person has read the server's notice: no device shows it again.
    func dismissNotice(account: String, id: String) {
        dismissedNotices.insert("\(account)/\(id)")
        Task {
            do { try await call { try $0.dismissNotice(account: account, id: id) } } catch { show(error) }
        }
    }

    func show(_ e: Error) {
        if case PlaintextError.SignedOut = e { reload() }
        // Work a lock cut short: the lock screen says nothing about it.
        if case PlaintextError.Locked = e, locked { return }
        banner = errorText(e)
    }

    func flash(_ text: String, icon: String = "checkmark.circle.fill", undo: (() -> Void)? = nil, long: Bool = false) {
        withAnimation(.easeOut(duration: 0.2)) { toast = Toast(text: text, icon: icon, undo: undo, long: long) }
    }

    func copy(_ text: String, what: String) {
        Clipboard.copy(text, seconds: Prefs.clipboard)
        flash("\(what) copied")
    }

    // MARK: Accounts

    func known(_ id: String) -> KnownAccount? { known.first { $0.id == id } }

    func account(_ id: String) -> AccountInfo? { accounts.first { $0.id == id } }
    var lockedAccounts: [KnownAccount] { known.filter { k in !accounts.contains { $0.id == k.id } } }

    /// Right after signup or sign-in: keep the account and its Secret Key, before
    /// the Emergency Kit is even on screen (the app may be killed there).
    func remember(_ info: AccountInfo, secretKey: String, unlock: UnlockData?) {
        let k = KnownAccount(id: info.id, server: info.server, username: info.username)
        if known.isEmpty { onboarding = true }
        settingUp = true
        // Same name, same keychain items: an old account of a reset server is gone,
        // with its stored session (a signup that didn't sign in stores none to replace it)
        // and the ids of its sessions. Its Secret Key is overwritten right below.
        for old in known where old.name == k.name && old.id != k.id { Keychain.forget(old) }
        known.removeAll { $0.id == k.id || $0.name == k.name }
        known.append(k)
        Keychain.saveSecretKey(secretKey, for: k)
        // Only recorded now (ending the old ones waits for `added`): if the app quits
        // on the Kit step, the next new session ends this one.
        if let unlock { recordSession(unlock, for: k) }
    }

    /// Onboarding is done: store what unlocks the account and open it. Without
    /// `unlock` (signup made the account, but signing in right after failed) it
    /// stays locked and opens with its password, like any locked account.
    func added(_ info: AccountInfo, unlock: UnlockData?, secretKey: String) {
        remember(info, secretKey: secretKey, unlock: unlock)
        onboarding = false
        settingUp = false
        guard let unlock, let k = known(info.id) else { return }
        saveSession(unlock, for: k)
        locked = false
        reload()
        showProblems()
        let gen = lockGen
        Task {
            // The app locked meanwhile (say, while writing the kit down): open it again.
            if account(info.id) == nil, !core.accounts().contains(where: { $0.id == info.id }) {
                do {
                    // From this device's copies: the sync below checks the session with the server.
                    _ = try await call { try $0.resumeLocal(server: k.server, unlock: unlock) }
                } catch {
                    if case PlaintextError.SignedOut = error { Keychain.forget(k, sessionOnly: true) }
                    show(error)
                }
                if lockedSince(gen) { return }
            }
            reload()
            // It couldn't be opened again (signed out meanwhile): back to the lock screen.
            if accounts.isEmpty, !locked { return lock() }
            await syncAll()
        }
    }

    func saveSession(_ u: UnlockData, for k: KnownAccount) {
        // Its id first: an extension removes a session the server ended only while it's the newest id (`AppGroup.catchUp`).
        endReplaced(by: u, for: k)
        if !sessionsStored {
            Keychain.forget(k, sessionOnly: true)
        } else if !Keychain.saveSession(u, for: k, protected: true) {
            // The password still works: say why the next unlock asks for it.
            banner = "This device couldn't set up unlocking with \(Biometrics.name ?? Biometrics.fallback), so use your password for now. Try turning it off and on again in Settings."
        }
    }

    /// This device's sessions of each account are kept by id (`Keychain.sessionIds`).
    /// A new one ends those it replaces, which nothing could log out: a password
    /// unlock overwrote the token biometrics kept, or the app quit while one was
    /// open. Ids it couldn't end yet (offline, locked meanwhile) are tried again
    /// with the next new session.
    private func endReplaced(by u: UnlockData, for k: KnownAccount) {
        let new = sessionId(token: u.token)
        let old = recordSession(u, for: k)
        guard !old.isEmpty else { return }
        Task {
            var left: [String] = []
            for (i, id) in old.enumerated() {
                do {
                    try await call { try $0.endOwnSession(account: k.id, id: id) }
                } catch PlaintextError.Network {
                    // Unreachable (a hanging server times out each one): the rest wait
                    // for the next try instead of holding the account up meanwhile.
                    left += old[i...]
                    break
                } catch { left.append(id) }
            }
            // Not after a sign-out meanwhile, nor over a newer session's list.
            guard known(k.id) != nil, Keychain.sessionIds(for: k).last == new else { return }
            Keychain.saveSessionIds(left + [new], for: k)
        }
    }

    /// Keeps `u`'s session as the account's newest; returns the earlier ones.
    @discardableResult
    private func recordSession(_ u: UnlockData, for k: KnownAccount) -> [String] {
        let new = sessionId(token: u.token)
        // ponytail: the 20 newest; older ones lapse with the server's 30-day session expiry.
        let old = Array(Keychain.sessionIds(for: k).filter { $0 != new }.suffix(20))
        Keychain.saveSessionIds(old + [new], for: k)
        return old
    }

    /// May a sign-in or signup that started in lock generation `gen` add its
    /// account? Yes on first run, while unlocked, or after the owner's check.
    func mayAdd(since gen: Int) -> Bool { known.isEmpty || onboarding || !locked || ownerGen == gen }

    /// The lock screen's "Sign in with your Emergency Kit" opens only after
    /// Face ID / Touch ID or the device passcode: otherwise anyone holding the
    /// device could add their own account and reach the app's settings.
    func confirmOwnerToAdd() async -> Bool {
        guard await authenticate(reason: "Confirm it's you to add an account") != nil else { return false }
        // Read after the prompt: it can deactivate the app (a lock with "Immediately").
        ownerGen = lockGen
        Activity.reset()
        return true
    }

    /// The owner's check allows a lock-screen sign-in right now.
    var ownerCheckActive: Bool { locked && ownerGen == lockGen }

    /// The lock screen's sign-in sheet closed: what the check allowed ends.
    func endOwnerCheck() {
        if locked { ownerGen = nil }
    }

    /// Re-store every unlocked account's session after the biometrics setting changes.
    func biometricsChanged() {
        // Off: nothing may open without a password, locked accounts included.
        guard sessionsStored else {
            for k in known { Keychain.forget(k, sessionOnly: true) }
            return
        }
        Task {
            for k in known where account(k.id) != nil {
                guard let u = try? await call({ try $0.unlockData(account: k.id) }) else { continue }
                saveSession(u, for: k)
            }
        }
    }

    /// Nothing in the keychain can resume a session: biometrics are off or unavailable.
    private var sessionsStored: Bool { UserDefaults.standard.bool(forKey: Prefs.biometrics) && Biometrics.available }

    /// Face ID, Touch ID or the passcode before the Secret Key leaves this device; one without a passcode can't ask.
    func confirmOwner(reason: String) async -> Bool {
        guard LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { return true }
        return await throughPrompt { await authenticate(reason: reason) != nil }
    }

    /// A system prompt (Touch ID, a security key's) may take the Mac app out of the front: that isn't leaving it
    /// ("Immediately" mustn't lock). Left for another app meanwhile, it locks once the prompt closes (`lockIfLeft`).
    /// Each prompt goes through this on its own, since coming back to the front between two of them resets
    /// `external`; a flow of several passes `lockAfter: false` and calls `lockIfLeft` once at its end, since the app
    /// may not be back in front yet the moment a prompt answers. (On iOS the prompts never background the app.)
    func throughPrompt<T>(lockAfter: Bool = true, _ work: () async throws -> T) async rethrows -> T {
        #if os(macOS)
        external = true
        defer {
            external = false
            if lockAfter { lockIfLeft() }
        }
        #endif
        return try await work()
    }

    func lockIfLeft() {
        #if os(macOS)
        if UserDefaults.standard.integer(forKey: Prefs.autoLockMinutes) == 0 && !NSApp.isActive { lock() }
        #endif
    }

    private func authenticate(reason: String) async -> LAContext? {
        let ctx = LAContext()
        #if os(iOS)
        ctx.localizedFallbackTitle = "Use Passcode"
        #endif
        do {
            try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
            return ctx
        } catch {
            return nil
        }
    }

    /// One Face ID / Touch ID / Apple Watch prompt opens every account that has a stored session.
    func unlockWithBiometrics() async {
        guard locked, !unlocking, known.contains(where: Keychain.hasSession) else { return }
        unlocking = true
        defer { unlocking = false }
        guard let ctx = await authenticate(reason: "Unlock your vaults") else { return }
        // Read after the prompt: it can deactivate the app (a lock with "Immediately"),
        // and nothing was opened before it.
        await resumeAll(context: ctx, gen: lockGen)
    }

    private func resumeAll(context: LAContext, gen: Int) async {
        var errors: [String] = []
        for k in known {
            guard account(k.id) == nil, let u = Keychain.session(for: k, context: context) else { continue }
            let newest = Keychain.sessionIds(for: k).last
            do {
                // From this device's copies: the sync after the unlock checks the session with the server.
                _ = try await call { try $0.resumeLocal(server: k.server, unlock: u) }
            } catch PlaintextError.SignedOut {
                Keychain.forget(k, sessionOnly: true)
                errors.append("\(k.name) was signed out. Enter its password to sign in again.")
            } catch {
                errors.append(errorText(error))
            }
            // Open (a rollback or changed key opens it with an error too): a session
            // stored before ids were recorded, or one a quit sign-in replaced, is the
            // current one. Not if a password unlock saved a newer one meanwhile.
            if core.accounts().contains(where: { $0.id == k.id }), Keychain.sessionIds(for: k).last == newest {
                endReplaced(by: u, for: k)
            }
            if lockedSince(gen) { return }
        }
        reload()
        if !accounts.isEmpty { locked = false }
        if let e = errors.first { banner = e }
        showProblems()
        if !locked { Task { await syncAll() } }
    }

    /// Unlock one account with its password (online: the password opens the
    /// account through the server, with the Secret Key kept on this device).
    func unlock(_ k: KnownAccount, password: String) async throws {
        guard let sk = Keychain.secretKey(for: k) else {
            throw PlaintextError.BadSecretKey(message: Biometrics.available
                ? "This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."
                : "This device lost its copy of the Secret Key. Remove the account from this device, then sign in to it again with your Emergency Kit.")
        }
        let gen = lockGen
        let r = try await login(server: k.server, secretKey: sk, password: password)
        unlocked(k, r, since: gen)
    }

    /// Signs in. When the account needs its security key, this throws `KeyNeeded`
    /// and sets `keyPage`, for `KeyStepView` to finish.
    func login(server: String, secretKey: String, password: String) async throws -> LoginResult {
        do {
            return try await call { try $0.login(server: server, secretKey: secretKey, password: password) }
        } catch PlaintextError.KeyNeeded(let m) {
            keyPage = core.pendingKeyPage()
            throw PlaintextError.KeyNeeded(message: m)
        }
    }

    func cancelKeyStep() {
        core.cancelLogin()
        keyPage = nil
    }

    /// After the password (and the security key, if it took one) signed `k` in.
    func unlocked(_ k: KnownAccount, _ r: LoginResult, since gen: Int) {
        // A sign-in finished for another account than this screen started: keep nothing under the wrong name.
        guard r.account.id == k.id else {
            lock()
            banner = "That sign-in was for another account. Unlock again."
            return
        }
        saveSession(r.unlock, for: k)
        if lockedSince(gen) { return }
        reload()
        locked = false
        showProblems()
        Task { await syncAll() }
    }

    func lock() {
        cancelKeyStep()
        purging = nil
        // The lock screen's sign-in sheet closes too: what the owner's check allowed
        // ends with this lock.
        if settingUp && !onboarding || ownerCheckActive {
            settingUp = false
            addAborted += 1
        }
        lockGen += 1
        reviewing = nil
        if banner == bannerUnsent?.text { banner = nil }
        bannerUnsent = nil
        closeCore()
        EmergencyKit.dismissPrint()
        Clipboard.clear()
        AppModel.wipeTemporary()
        accounts = []
        items = []
        vaults = []
        watch = []
        inbox = [:]
        selection = nil
        editor = nil
        toast = nil
        locked = true
        // The Safari extension locks too, on its next question.
        AppGroup.defaults.set(Date().timeIntervalSince1970, forKey: "lockedAt")
    }

    /// Without a stored session the next unlock signs in again, so end these.
    /// Not mid-onboarding, though: the first account's session is about to be stored.
    private func closeCore() {
        core.lock(endSessions: !sessionsStored && !onboarding)
    }

    /// A lock happened since `gen` was read. If the app is still locked, close
    /// again whatever an unlock that was under way put back into Rust.
    func lockedSince(_ gen: Int) -> Bool {
        guard gen != lockGen else { return false }
        if locked { closeCore() }
        return true
    }

    /// An added account's sign-in or signup came back after its sheet went away,
    /// or after a lock (which closes the lock screen's sheet too): the account
    /// stays on this device (its Secret Key is kept), the sheet closes, and nothing
    /// stays open in Rust while the app is locked. The first account's onboarding
    /// goes on through a lock.
    func addInterrupted(_ flow: Flow, since gen: Int) -> Bool {
        guard flow.closed || (gen != lockGen && !onboarding) else { return false }
        settingUp = false
        // Only a sheet still up needs closing: a late result from one that's gone
        // mustn't close a new sign-in sheet.
        if !flow.closed { addAborted += 1 }
        if locked { closeCore() }
        if gen != lockGen, locked { banner = "Plaintext locked before the account was ready. Enter its password to open it." }
        return true
    }

    /// Forget an account this device can't open any more (its Secret Key is
    /// gone). Its sealed copies stay, with any edits that never synced: signing
    /// in again with the Emergency Kit picks them up.
    func removeFromDevice(_ id: String) {
        guard let k = known(id) else { return }
        known.removeAll { $0.id == id }
        if known.isEmpty { Prefs.reset() }
        Keychain.forget(k)
    }

    /// `deleted`: the core deleted the account and its copies already, so the server has nothing left to end.
    func signOut(_ id: String, deleted: Bool = false) {
        guard let k = known(id) else { return }
        let wasOpen = account(id) != nil
        known.removeAll { $0.id == id }
        if known.isEmpty { Prefs.reset() }
        inbox[id] = nil
        let gen = lockGen
        Task {
            // A locked account's session ends with the token the keychain kept,
            // which asks for Face ID / Touch ID first.
            let stored = !deleted && !wasOpen && Keychain.hasSession(for: k) ? await Task.detached { Keychain.session(for: k, context: nil) }.value : nil
            // Replaced sessions not ended yet go too.
            let replaced = Keychain.sessionIds(for: k)
            Keychain.forget(k)
            if !deleted { _ = try? await call { $0.signOut(account: id, server: k.server, stored: stored, replaced: replaced) } }
            reload()
            // Its inbox left before the account did, when the badge couldn't update yet.
            updateBadge()
            // Nothing open any more: back to the lock screen (or first run). Not after a
            // lock meanwhile: locking again would drop an unlock or a sign-in sheet since.
            if gen == lockGen, accounts.isEmpty, !locked { lock() }
        }
    }

    // MARK: Data

    /// Re-read lists from Rust's in-memory copies (cheap; no network).
    func reload() {
        accounts = core.accounts()
        // The dialog describes the warning it opened on: one that now reads differently
        // (no longer shared, say) or is gone needs a new review.
        if let r = reviewing, warning(account: r.account, vault: r.vault) != r.warning { reviewing = nil }
        vaults = core.vaults()
        tags = core.tags()
        watch = core.watchtower()
        var list: [ItemSummary]
        switch nav ?? .all {
        case .vault(let a, let v): list = core.items(account: a, vault: v, query: query, archived: false)
        case .archive: list = core.items(account: nil, vault: nil, query: query, archived: true)
        case .trash: list = core.trashedItems(query: query)
        case .favorites: list = core.items(account: nil, vault: nil, query: query, archived: false).filter(\.favorite)
        case .tag(let t): list = core.items(account: nil, vault: nil, query: query, archived: false).filter { $0.tags.contains(t) }
        default: list = core.items(account: nil, vault: nil, query: query, archived: false)
        }
        if UserDefaults.standard.bool(forKey: Prefs.sortRecent), nav != .trash { list.sort { $0.updated > $1.updated } }
        items = list
        refreshAutoFill()
        if !accounts.isEmpty { Prefs.shareWithExtensions() }
    }

    /// The system's AutoFill suggestions, once AutoFill is turned on (in the
    /// system's settings, perhaps while the app was in the background).
    /// Only with every account open: the list replaces the whole store. `again`
    /// writes it even if unchanged: AutoFill may have been turned off and on
    /// meanwhile. Asked while locked, that waits for the unlock.
    func refreshAutoFill(again: Bool = false) {
        #if DEBUG && os(macOS)
        // The store screenshots' Debug build has the release app's bundle id: its demo logins stay out of AutoFill.
        if ProcessInfo.processInfo.environment["PT_SIGNIN"] != nil { return }
        #endif
        autoFillStale = autoFillStale || again
        let open = Set(core.accounts().map(\.id))
        let ids = Set(known.map(\.id))
        // By id: an account signing out is out of `known` before it leaves the core.
        guard !ids.isEmpty, ids.isSubset(of: open) else { return }
        AutoFillStore.update(core.autofillIdentities().filter { ids.contains($0.accountId) }, again: autoFillStale)
        autoFillStale = false
    }

    private var autoFillStale = false

    /// Inbox entries saved or dismissed here: gone from the server, so a sync that
    /// started before can't bring them back.
    var droppedInbox = Set<String>()

    /// `quiet` leaves out being offline, which the automatic syncs run into
    /// all the time; a pull to refresh says so.
    func syncAll(quiet: Bool = true) async {
        guard !locked else { return }
        if !quiet { loud = true }
        guard !syncing else { return }
        syncing = true
        // Only a sync that began before a drop can bring its entry back; this one asks the server afresh.
        droppedInbox.removeAll()
        defer { (syncing, loud) = (false, false) }
        let ids = accounts.map(\.id)
        let gen = lockGen
        var firstError: Error?
        await withTaskGroup(of: (String, Error?, [InboxEntry]?).self) { g in
            for id in ids {
                g.addTask { [core] in
                    await Task.detached {
                        do {
                            try core.sync(account: id)
                            return (id, nil, try? core.inbox(account: id))
                        } catch {
                            return (id, error, nil)
                        }
                    }.value
                }
            }
            for await (id, err, box) in g {
                // Locked meanwhile: keep nothing decrypted.
                if gen != lockGen { continue }
                if let box { inbox[id] = box.filter { !droppedInbox.contains($0.id) } }
                if let err, !(err is CancellationError) {
                    if case PlaintextError.Network = err, !loud { continue }
                    if case PlaintextError.Locked = err { continue }
                    if case PlaintextError.SignedOut = err, let k = known(id) {
                        // Keep this device's copies: they hold the rollback guard and pins.
                        Keychain.forget(k, sessionOnly: true)
                        core.forget(account: id)
                        inbox[id] = nil
                        // Named: a biometric unlock opens every account before this sync finds which one was signed out.
                        firstError = firstError ?? PlaintextError.SignedOut(message: "\(k.name) was signed out. Enter its password to sign in again.")
                    }
                    firstError = firstError ?? err
                }
            }
        }
        if gen != lockGen {
            // Unlocked again meanwhile: that unlock's sync was skipped while this one ran.
            if !locked { Task { await syncAll() } }
            return
        }
        reload()
        // Now that the plans are fresh, transactions their servers haven't heard of yet can find their accounts.
        Task { await Purchases.resend(self) }
        // Also when the count didn't change: the icon may still show one from before a relaunch.
        updateBadge()
        // The server signed this device out of its only open account.
        // (Not when there was none to begin with: `added()` may still be resuming one.)
        if accounts.isEmpty, !ids.isEmpty, !locked { lock() }
        if let firstError {
            show(firstError)
        } else {
            showProblems()
        }
    }

    /// What the last sync or sign-in couldn't do (vaults that didn't verify, a damaged copy).
    private func showProblems() {
        // Sent after all (made a writer again), dropped elsewhere, or its warning now reads
        // differently (no longer shared, say): its banner goes, so the current one shows.
        if let u = bannerUnsent, u.text == banner, warning(account: u.account, vault: u.vault).map(problemText) != u.text {
            banner = nil
        }
        let all = accounts.flatMap { a in zip(a.problems, zip(a.problemVaults, a.problemUnsent)).map { (account: a.id, text: $0, leave: $1.0, unsent: $1.1) } }
        // The banner shows one at a time, each in turn: the same one every time would
        // hide the rest (a vault that didn't verify, or another's Review).
        guard banner == nil, !all.isEmpty else { return }
        let p = all[problemTurn % all.count]
        problemTurn += 1
        let text = problemText(p.text)
        banner = text
        bannerLeave = p.leave.map { (text, p.account, $0) }
        bannerUnsent = p.unsent.map { (text, p.account, $0) }
    }

    /// Ask the server what leaving would do, to confirm with `leaveDialog`.
    func leaveRequest(account: String, vault: String) async -> LeaveRequest? {
        do {
            let check = try await call { try $0.leaveCheck(account: account, vault: vault) }
            return LeaveRequest(account: account, vault: vault, check: check)
        } catch {
            show(error)
            return nil
        }
    }

    /// What dropping a vault's unsent changes would lose, to confirm with `unsentDialog`.
    func unsentRequest(account: String, vault: String) async -> UnsentRequest? {
        let gen = lockGen
        do {
            let changes = try await call { try $0.unsentChanges(account: account, vault: vault) }
            if lockedSince(gen) { return nil }
            // Its warning gone meanwhile (a sync cleared it): nothing to review.
            guard let w = warning(account: account, vault: vault) else { return nil }
            return UnsentRequest(account: account, vault: vault, changes: changes, warning: w)
        } catch {
            // Locked meanwhile: no error over the lock screen either.
            if !lockedSince(gen) { show(error) }
            return nil
        }
    }

    func leave(_ r: LeaveRequest) async {
        // A problem about the vault shown on the banner goes with it (the client drops them all).
        let shown = banner
        let isProblem = { (b: String?) in self.account(r.account)?.problems.contains { self.problemText($0) == b } ?? false }
        // (Or the banner offered this leave, though a sync since cleared its problem.)
        let wasProblem = isProblem(shown) || bannerLeave.map { $0.text == shown && $0.account == r.account && $0.vault == r.vault } == true
        do {
            try await call { try $0.leaveVault(account: r.account, vault: r.vault) }
            if case .vault(r.account, r.vault)? = nav { nav = .all }
            reload()
            if wasProblem, banner == shown, !isProblem(shown) { banner = nil }
            showProblems()
            flash("Left \(r.check.name ?? "the vault")")
        } catch {
            // The server may have taken the leave before a local save failed.
            reload()
            show(error)
        }
    }

    /// The sync warning that offers to drop this vault's unsent changes, if any.
    private func warning(account: String, vault: String) -> String? {
        accounts.first { $0.id == account }.flatMap { a in zip(a.problems, a.problemUnsent).first { $0.1 == vault }?.0 }
    }

    func discard(_ r: UnsentRequest) async {
        // Its banner goes at once, so it can't be confirmed twice.
        if let u = bannerUnsent, u.account == r.account, u.vault == r.vault, u.text == banner { banner = nil }
        let gen = lockGen
        do {
            let n = try await call { try $0.discardChanges(account: r.account, vault: r.vault) }
            // Locked meanwhile: nothing shows over the lock screen.
            if lockedSince(gen) { return }
            reload()
            showProblems()
            flash(n == 0 ? "Nothing was left to drop" : "Dropped \(n) unsent change\(n == 1 ? "" : "s")")
        } catch {
            if lockedSince(gen) { return }
            reload()
            show(error)
        }
    }

    /// The client's text can end with a CLI hint; the app has its own Verify screen and Leave action.
    func problemText(_ p: String) -> String { capitalized(p.components(separatedBy: " (plaintext ").first ?? p) }

    private func capitalized(_ s: String) -> String { s.prefix(1).uppercased() + s.dropFirst() }

    var navTitle: String {
        switch nav ?? .all {
        case .all: return "All items"
        case .favorites: return "Favorites"
        case .archive: return "Archive"
        case .trash: return "Recently Deleted"
        case .vault(let a, let v): return vault(account: a, id: v)?.name ?? "Vault"
        case .tag(let t): return "#\(t)"
        default: return "Items"
        }
    }

    var inboxCount: Int { inbox.values.reduce(0) { $0 + $1.filter { !$0.id.isEmpty }.count } }

    /// The inbox count on the app icon, once every open account's inbox came in since
    /// unlocking (it starts empty): until then, or locked, the last count stays.
    func updateBadge() {
        if !locked, accounts.allSatisfy({ inbox[$0.id] != nil }) { AppBadge.show(inboxCount) }
    }

    func vault(_ ref: ItemRef) -> VaultInfo? { vaults.first { $0.accountId == ref.account && $0.id == ref.vault } }
    func canEdit(_ ref: ItemRef) -> Bool { vault(ref)?.role.map { $0 != .reader } ?? false }
    func vault(account: String, id: String) -> VaultInfo? { vaults.first { $0.accountId == account && $0.id == id } }

    /// Where a new item goes: the selected vault if it's writable, else the
    /// default vault of the selected (or first) account.
    func newItemTarget() -> (String, String)? {
        if case .vault(let a, let v)? = nav, let vi = vault(account: a, id: v), let r = vi.role, r != .reader { return (a, v) }
        let acct: String? = { if case .vault(let a, _)? = nav { return a }; return accounts.first?.id }()
        guard let acct, let d = vaults.first(where: { $0.accountId == acct && $0.isDefault }) else { return nil }
        return (acct, d.id)
    }

    func newItem(kind: String = "login") {
        guard let (a, v) = newItemTarget() else {
            banner = "There's no vault you can add items to yet."
            return
        }
        var data = itemTemplate(kind: kind)
        if kind == "login" || kind == "password" {
            data.password = generateFor(.item, prefill: true)
        }
        editor = EditorRequest(account: a, vault: v, item: nil, data: data)
    }

    func edit(_ ref: ItemRef) {
        guard let data = try? core.item(account: ref.account, vault: ref.vault, id: ref.item) else { return }
        editor = EditorRequest(account: ref.account, vault: ref.vault, item: ref.item, data: data)
    }

    func summary(_ key: String?) -> ItemSummary? {
        guard let key else { return nil }
        return items.first { $0.key == key } ?? core.items(account: nil, vault: nil, query: "", archived: false).first { $0.key == key }
            ?? core.items(account: nil, vault: nil, query: "", archived: true).first { $0.key == key }
            ?? core.trashedItems(query: "").first { $0.key == key }
    }

    /// Items whose favorite/archive change is on its way: both flags go together, so a second
    /// tap before the first reloads would send a stale one and undo it.
    @Published var flagging = Set<String>()

    func setFlags(_ ref: ItemRef, favorite: Bool, archived: Bool) {
        guard flagging.insert(ref.id).inserted else { return }
        Task {
            saving += 1
            defer { saving -= 1; flagging.remove(ref.id) }
            do {
                try await call { try $0.setFlags(account: ref.account, vault: ref.vault, id: ref.item, favorite: favorite, archived: archived) }
                reload()
            } catch { show(error) }
        }
    }

    /// Deleting moves the item to Recently Deleted, with Undo on the toast instead of asking first.
    func delete(_ ref: ItemRef, title: String) {
        if selection == ref.id { selection = nil }
        let gen = lockGen
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                try await call { try $0.trashItem(account: ref.account, vault: ref.vault, id: ref.item) }
                // Locked meanwhile (offline, the call can wait out a timeout): nothing to show.
                guard gen == lockGen else { return }
                reload()
                flash("Moved \(title.isEmpty ? "Untitled" : title) to Recently Deleted", icon: "trash", undo: { [weak self] in self?.restore(ref) })
            } catch { show(error) }
        }
    }

    /// Bring an item back from Recently Deleted.
    func restore(_ ref: ItemRef) {
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                try await call { try $0.restoreItem(account: ref.account, vault: ref.vault, id: ref.item) }
                reload()
            } catch { show(error) }
        }
    }

    /// Delete an item in Recently Deleted for good (`purging`, once confirmed).
    func deleteForGood(_ ref: ItemRef) {
        if selection == ref.id { selection = nil }
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                try await call { try $0.purgeItem(account: ref.account, vault: ref.vault, id: ref.item) }
                purged = ref.id
                reload()
            } catch { show(error) }
        }
    }

    /// Copy one field of an item from a list row or a shortcut.
    func copyField(_ ref: ItemRef, _ which: String) {
        guard let d = try? core.item(account: ref.account, vault: ref.vault, id: ref.item) else { return }
        switch which {
        case "username": if !d.username.isEmpty { copy(d.username, what: "Username") }
        case "totp": if let c = totpCode(spec: d.totp) { copy(c.code, what: "One-time code") }
        default: if !d.password.isEmpty { copy(d.password, what: "Password") }
        }
    }

    /// The breach check: only five characters of each password's SHA-1 leave the device.
    /// Throws when a lookup fails, rather than report a partial check as clean.
    func runBreachCheck() async throws {
        let gen = lockGen
        var found: [String: UInt64] = [:]
        var seen: [String: UInt64] = [:]
        for s in try await call({ $0.breachItems() }) {
            // Read now, not when listed: one that has become the account password meanwhile is skipped too.
            guard let pw = try await call({ $0.breachPassword(account: s.accountId, vault: s.vaultId, id: s.id) }) else { continue }
            let n: UInt64
            if let cached = seen[pw] { n = cached } else {
                let c = try await call { _ in try breachCount(password: pw) }
                seen[pw] = c
                n = c
            }
            if n > 0 { found[s.key] = n }
        }
        // Locked meanwhile: the items after the lock were skipped, so this count would be short.
        if gen == lockGen { breached = found }
    }
}
