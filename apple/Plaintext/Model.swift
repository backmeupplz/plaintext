import Combine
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

/// An item's earlier version open in its place (UI.md "Item detail" → History), by when it was saved: a sync can
/// shift the versions' indexes.
struct OpenVersion: Hashable {
    var ref: ItemRef
    var at: UInt64
}

extension ItemSummary {
    var ref: ItemRef { ItemRef(account: accountId, vault: vaultId, item: id) }
    var key: String { ref.id }
}

extension WatchItem {
    var ref: ItemRef { ItemRef(account: accountId, vault: vaultId, item: id) }
}

extension VaultInfo {
    var key: String { "\(accountId)/\(id)" }
}

/// Sidebar sections (Mac and iPad) and the phone's vault picker.
enum Nav: Hashable {
    case all, favorites, nearby, archive, trash, watchtower, inbox, agents, vaults
    /// The gear over the iPad's sidebar. (On the Mac it's a window of its own.)
    case settings
    case vault(account: String, id: String)
    /// An account's settings, from its heading over its vaults, and its People.
    case account(String), people(String)
    /// One kind of item (`login`), or the items with one tag.
    case kind(String)
    case tag(String)
}

/// A kind or a tag the vaults hold outside Archive, with how many: a sidebar row (the phone's vault menu).
struct Count: Hashable {
    var name: String
    var n: Int
    /// For someone's own kind: the picture its items have (`ItemSummary.icon`).
    var icon = ""
}

/// A move of many items (UI.md "Selecting many"), as its sheet shows it: the step it's at, then how it went.
@MainActor
final class Moving: ObservableObject, Identifiable {
    let objectWillChange = ObservableObjectPublisher()
    let name: String
    let count: Int
    @Tracked var step = MoveStep.checking
    /// What it did, once done, and the items it couldn't move.
    @Tracked var result: String? = nil
    @Tracked var failures: [String] = []
    /// Its sheet is up: *Close* leaves the move running, and a toast says how it went.
    @Tracked var shown = true

    init(name: String, count: Int) {
        self.name = name
        self.count = count
    }
}

/// Told each step of a move on the move's thread: handed to the main one, never calling back into the core.
private final class MoveProgress: MoveListener, @unchecked Sendable {
    let moving: Moving
    init(_ m: Moving) { moving = m }
    func step(step: MoveStep) { Task { @MainActor [moving] in moving.step = step } }
}

/// Renaming or removing a tag, once the person confirms (UI.md "Desktop sidebar").
enum TagAsk: Identifiable {
    case rename(String), remove(String)
    var id: String { switch self { case .rename(let t): return "r\(t)"; case .remove(let t): return "d\(t)" } }
    var tag: String { switch self { case .rename(let t), .remove(let t): return t } }
}

/// An item open in the editor.
struct EditorRequest: Identifiable {
    var id = UUID()
    var account: String
    var vault: String
    /// nil for a new item.
    var item: String?
    var data: ItemData
    /// Opened again after a Save this device refused (DESIGN "Saving an item"): the new item's id, the item as the
    /// editor first had it (what Cancel asks about), and why.
    var newId: String? = nil
    var original: ItemData? = nil
    var error: String? = nil
    /// A one-time code's link: the sheet asks which login it goes in first (`CodePicker`), so the rest is still empty.
    var code: String? = nil
}

enum Prefs {
    /// 0: as soon as Plaintext is left; `onDeviceLock`: no idle time, only when this device locks.
    static let autoLockMinutes = "autoLockMinutes"
    static let onDeviceLock = -1
    static let clipboardSeconds = "clipboardSeconds"
    /// Mac: copying an item's value minimizes the window (`MainWindow.stepAside`).
    static let minimizeAfterCopy = "minimizeAfterCopy"
    /// Mac: unlocked because a paired browser asked, the window goes back to where it was (Bridge.swift `unlock`).
    static let stepAside = "stepAside"
    static let linkPage = "linkPage"
    static let biometrics = "biometrics"
    static let hideOnShare = "hideOnScreenShare"
    static let recentServers = "recentServers"
    static let breachCheck = "breachCheck"
    static let sortRecent = "sortRecent"
    /// The sidebar's Categories are open, listing each kind of item.
    static let categoriesOpen = "categoriesOpen"
    /// Its Tags are open, and the accounts whose vaults are folded away there (`AccountIds`).
    static let tagsOpen = "tagsOpen"
    static let foldedAccounts = "foldedAccounts"
    /// Settings' *Website icons*: each site's own icon, asked from that site (DESIGN.md "Website icons").
    static let siteIcons = "siteIcons"
    /// Mac: Quick Access's shortcut (`HotKey.choices` or "Off"), staying in the menu bar when the window closes,
    /// locking then, and whether the system was asked once to let Quick Access type (QuickAccess.swift).
    static let quickAccessKey = "quickAccessKey"
    static let keepRunning = "keepRunning"
    static let lockOnClose = "lockOnClose"
    static let askedToType = "askedToType"
    /// Mac: the SSH agent (SSHAgent.swift).
    static let sshAgent = "sshAgent"

    static func register() {
        #if !DEBUG
        // Launch arguments (`-linkPage …`) would override these settings.
        UserDefaults.standard.removeVolatileDomain(forName: UserDefaults.argumentDomain)
        #endif
        UserDefaults.standard.register(defaults: [autoLockMinutes: 10, clipboardSeconds: 90, linkPage: defaultLinkPage(), biometrics: true, hideOnShare: true, quickAccessKey: "⇧⌘Space", keepRunning: true, siteIcons: true, stepAside: true, tagsOpen: true])
    }

    static var clipboard: Int { UserDefaults.standard.integer(forKey: clipboardSeconds) }

    /// The Safari extension locks and clears the clipboard on the app's times.
    static func shareWithExtensions() {
        for k in [autoLockMinutes, clipboardSeconds] { AppGroup.defaults.set(UserDefaults.standard.integer(forKey: k), forKey: k) }
    }

    /// The last account left this device: whoever sets it up next starts from the defaults.
    @MainActor static func reset() {
        for k in [autoLockMinutes, clipboardSeconds, minimizeAfterCopy, linkPage, biometrics, hideOnShare, recentServers, breachCheck, sortRecent, quickAccessKey, keepRunning, lockOnClose, siteIcons, tagsOpen, foldedAccounts] {
            UserDefaults.standard.removeObject(forKey: k)
        }
        for k in [AppGroup.offerLogins, AppGroup.signInAutomatically, AppGroup.neverHereKey, AppGroup.newExactKey] { AppGroup.defaults.removeObject(forKey: k) }
        AppGroup.applyNewExact()
        RatingPrompt.forget()
        #if os(macOS)
        HotKey.apply() // the default shortcut again
        SSHAgent.shared.reset()
        #endif
    }
}

/// Accounts by id, for `@AppStorage`.
struct AccountIds: RawRepresentable, Equatable {
    var ids: Set<String> = []
    init() {}
    init(rawValue: String) { ids = Set(rawValue.split(separator: " ").map(String.init)) }
    var rawValue: String { ids.sorted().joined(separator: " ") }
}

extension Binding {
    /// A binding to the model whose value is read at once as well: Observation redraws a view for what its body reads,
    /// and SwiftUI reads a binding's value later, outside the body (a List's selection, a sheet's item).
    init(reading get: @escaping () -> Value, set: @escaping (Value) -> Void) {
        _ = get()
        self.init(get: get, set: set)
    }
}

extension AppModel {
    /// `$model.nav`, read at once as `Binding(reading:)` is.
    func binding<V>(_ path: ReferenceWritableKeyPath<AppModel, V>) -> Binding<V> {
        Binding(reading: { self[keyPath: path] }, set: { self[keyPath: path] = $0 })
    }
}

#if os(macOS)
/// `changed` after each change to what `read` reads, on the main queue once the change is made.
@MainActor func onChanges(_ read: @escaping @MainActor () -> Void, _ changed: @escaping @MainActor () -> Void) {
    withObservationTracking { read() } onChange: { DispatchQueue.main.async { changed(); onChanges(read, changed) } }
}
#endif

@MainActor
final class AppModel: ObservableObject {
    let objectWillChange = ObservableObjectPublisher()
    let core: PlaintextApp
    /// The website icons fetched since the last unlock.
    let icons: SiteIcons

    /// Accounts on this device (signed in, locked or needing their password).
    @Tracked var known: [KnownAccount] { didSet { saveKnown(oldValue) } }
    @Tracked var accounts: [AccountInfo] = []
    @Tracked var locked = true {
        didSet {
            guard oldValue, !locked else { return }
            ownerGen = lockGen
            Activity.reset()
            RatingPrompt.used()
            #if os(macOS)
            // "Immediately": while the unlock's prompt is up, leaving isn't told from the prompt taking the front (Main's
            // Guard), so an app that isn't in front a moment after it opened, however it did, was left. (Quick Access,
            // over another app, locks as it goes, and after typing.)
            Task { @MainActor [gen = lockGen] in
                try? await Task.sleep(for: .seconds(1))
                if !locked && lockGen == gen && !external && QuickAccess.shared?.open != true && QuickAccess.shared?.typing != true { lockIfLeft() }
            }
            #endif
        }
    }
    @Tracked var unlocking = false
    /// The first account's onboarding is still on screen (Emergency Kit, biometrics)
    /// although `known` already holds the account.
    @Tracked var onboarding = false
    /// An account was just made or signed in and its kit or biometrics step is on screen.
    @Tracked var settingUp = false
    /// Bumped when a lock cuts an added account's setup short: the lock screen's
    /// sign-in sheet closes, so nobody finishes it (and opens the app) with one tap.
    @Tracked private(set) var addAborted = 0

    @Tracked var vaults: [VaultInfo] = []
    @Tracked var items: [ItemSummary] = []
    /// Bumped by every reload: an open item re-reads itself on it, as a sync can change what the list doesn't show
    /// (a passkey removed elsewhere, an item outside the list's filter).
    @Tracked private(set) var reloads = 0
    @Tracked var tags: [String] = []
    /// The kinds and tags the vaults hold outside Archive, each with how many: the sidebar's rows.
    @Tracked var kinds: [Count] = []
    @Tracked var tagCounts: [Count] = []
    /// Several items selected (UI.md "Selecting many"), by `ItemRef.id`; `selection` is then nil. `selecting`: the
    /// touch screen's *Select*, where a tap adds or removes one.
    @Tracked var picked = Set<String>()
    /// Entering it closes an open earlier version: the detail shows the selection, and ⌘C mustn't copy the hidden version.
    @Tracked var selecting = false {
        didSet {
            if selecting { openVersion = nil }
            if selecting != oldValue { settling = !selecting || picked.count == 1 }
        }
    }
    /// `selecting` just changed: a List clears its selection as its edit mode ends (and as it starts, with one item
    /// picked: set `picked` first), which isn't the person's doing (`listSelection`).
    private var settling = false
    /// A move of many on its way or just done, for its sheet.
    @Tracked var moving: Moving? = nil
    /// A tag to rename or remove, once the person confirms.
    @Tracked var tagAsk: TagAsk? = nil
    /// The draft of *Rename tag…*: the tag's name when it opens.
    @Tracked var tagDraft = ""
    /// A batch delete on its way: a second tap waits for it.
    @Tracked var deleting = false
    /// Item lists on screen (the phone's Items tab with no item open, the columns' list): ⌘A selects only there.
    @Tracked var listsShown = 0
    /// The phone's search watcher that last appeared (`SearchWatch`).
    @Tracked var searchWatch: UUID? = nil
    /// The items a drag onto a sidebar vault carries, and the drag's own token (`dragType`), which a drop must carry.
    @Tracked var dragging: (token: String, refs: [ItemRef])? = nil
    /// What a row's drag carries for this app alone; other apps get its title as text.
    nonisolated static let dragType = "com.borodutch.plaintext.drag"
    /// Warnings for after the unlock, each with the account it's about: a lock cut a move of many short, or a Save.
    @Tracked private var heldWarnings: [(account: String, text: String)] = []
    private func hold(_ account: String, _ text: String) {
        if !heldWarnings.contains(where: { $0 == (account, text) }) { heldWarnings.append((account, text)) }
    }
    /// A Save a lock came in on that the core couldn't keep all the same (`keep_locked`: signed out meanwhile, say), with
    /// the editor gone already: said once `account` opens again, or now if it's open.
    func saveCutOff(_ account: String) {
        let said = t("Plaintext locked before your last change was saved. Make it again.")
        if locked || self.account(account) == nil { hold(account, said) } else { banner = said }
    }
    @Tracked var watch: [WatchItem] = []
    /// Items with a finding dismissed (`setDismissed`), for Watchtower's Dismissed group.
    @Tracked var dismissed: [WatchItem] = []
    /// Items that look like copies of each other, a group in one vault each.
    @Tracked var duplicates: [DuplicateGroup] = []
    /// Items that share a password, a group for each.
    @Tracked var reused: [ReusedGroup] = []
    /// The list of Watchtower's to bring into view, asked for on an item's page: Home goes there, and it scrolls.
    @Tracked var watchList: Finding? = nil
    @Tracked var inbox: [String: [InboxEntry]] = [:]
    /// Your agents' sessions waiting to be let into a vault set to Ask me first, by account (`pollApprovals`).
    @Tracked var approvals: [String: [AgentApproval]] = [:]
    /// Each account's agents as last read (`loadAgents`): what Agents and an agent's page show.
    @Tracked var agents: [String: [AgentInfo]] = [:]
    /// An approval's notification was tapped: Home opens the Inbox (after the unlock, when locked).
    @Tracked var showInbox = false
    /// An item link opened from anywhere (DESIGN "Related items and item links"), until an unlock and a closed editor let
    /// it show its item. Or a one-time code's (DESIGN "One-time code links"), which waits the same way.
    @Tracked var itemLink: String? = nil
    /// `itemLink`'s item is here and waits for the editor to close, which asks about its changes first.
    @Tracked var linkFound = false
    /// A sync is looking for `itemLink`'s item.
    private var finding = false
    /// Open sheets, and pages while they work, that an item link or an approval's notification waits for (`staysOpen`, `holdsLinks`).
    @Tracked var holding: Set<UUID> = []
    /// An item to show is not in the phone's tab in view (a link's, one related to Watchtower's): Home goes to Items.
    @Tracked var showItems = false
    /// Passwords found in breaches (by item key), once the check ran.
    @Tracked var breached: [String: UInt64] = [:]
    /// `breached` is a finished check's (none found is a result too), though the list of breached sites may not have come.
    @Tracked var breachCounted = false
    /// The list of breached sites is here, so `watch` knows of them.
    @Tracked var sitesKnown = false

    @Tracked var nav: Nav? = .all { didSet { searchHeld = false; if nav != oldValue { endSelection(keepOne: false); dragging = nil; rateTurn = 0; if nav == .nearby { findNearby() } else { forgetPosition() } }; reload() } }
    /// An account's settings or People, opened from the phone's vault menu: its Settings tab shows them.
    @Tracked var accountPage: Nav? = nil
    /// Nearby's position, only while that list is open.
    let locator = Locator()
    /// Another of the iPhone's tabs is over the list, so Nearby neither looks nor holds a position.
    var listHidden = false {
        didSet {
            guard nav == .nearby, listHidden != oldValue, !locked else { return }
            if listHidden { forgetPosition(); requery() } else { findNearby() }
        }
    }
    private var here: (lat: Double, lon: Double, accuracy: Double)?
    /// How far away Nearby's items are, by `ItemSummary.key`.
    @Tracked private(set) var distances: [String: Double] = [:]
    @Tracked var query = "" { didSet { requery() } }
    /// The open item. Opening one (a click, ↑↓, a save, Quick Access) ends a selection of several.
    @Tracked var selection: String? = nil {
        didSet {
            if openVersion.map({ $0.ref.id != selection }) == true { openVersion = nil }
            if selection != nil, !selecting, !picked.isEmpty { picked = [] }
        }
    }
    /// Here, not in the item's view, so it stays open across a fold, and the copy shortcuts copy from it.
    @Tracked var openVersion: OpenVersion? = nil
    @Tracked var focusSearch = false
    /// The search field has focus, so ⌘C copies its text, not a password.
    @Tracked var searching = false
    /// The Mac's item list has the keyboard, in the window that has it (`ItemList.macList`): ⌘A picks its items.
    @Tracked var listFocused = false
    /// The Mac's search was asked for over an empty list (⌘F, or typing there): the list and its search stay until
    /// Escape or another list, rather than the empty state taking their place.
    @Tracked var searchHeld = false

    @Tracked var editor: EditorRequest? = nil
    /// Saves not kept on this device yet (the editor's, which may wait for a sync's request): quitting waits for them.
    @Tracked var savingHere = 0
    /// Of those, the ones this device refused (`MacDelegate` stays rather than quit).
    @Tracked var savesRefused = 0
    @Tracked var toast: Toast? = nil
    /// Bumped by a finished copy or save (`wentWell`), 0 once the rating dialog was decided on: `RootView` asks once the
    /// toast is gone.
    @Tracked var rateTurn = 0
    @Tracked var banner: String? = nil
    /// Server notices dismissed in this run (`dismissNotice`), as "account/notice": one the
    /// server didn't hear about (offline, say) doesn't keep coming back until the next launch.
    @Tracked private var dismissedNotices: Set<String> = []
    /// The first account's server notice (a change to its terms, say) the person hasn't dismissed.
    var notice: (account: AccountInfo, notice: NoticeInfo)? {
        accounts.lazy.compactMap { a in a.notice.flatMap { self.dismissedNotices.contains("\(a.id)/\($0.id)") ? nil : (a, $0) } }.first
    }
    /// A sign-in waiting for the account's security key (DESIGN "Signing in with a
    /// security key"): the server's approval page, which `KeyStepView` opens.
    @Tracked var keyPage: String? = nil
    /// The app went to the browser for the approval page: leaving it then doesn't
    /// lock with auto-lock set to immediately. Cleared when the app is active again.
    @Tracked var external = false
    /// Another app chose Plaintext in the system's Credential Exchange sheet: its
    /// token, kept until the import sheet is done with it (through a lock too).
    @Tracked var exchangeToken: UUID? = nil
    /// The file import running, or showing its end in an Import sheet (Import.swift).
    @Tracked var importRun: ImportRun? = nil
    /// The vault the banner's problem offers to leave, while that banner shows.
    @Tracked var bannerLeave: (text: String, account: String, vault: String)? = nil
    /// A vault to leave, once the person confirms (`leaveDialog`).
    struct LeaveRequest {
        let account: String
        let vault: String
        let check: LeaveCheck
        /// Nobody else is in it, so leaving deletes it.
        var deletes: Bool { check.others?.isEmpty == true }
    }
    /// The vault whose unsent changes the banner's problem offers to drop, while that banner shows.
    @Tracked var bannerUnsent: (text: String, account: String, vault: String)? = nil
    /// How many sync problems the banner has shown (`showProblems`).
    @Tracked private var problemTurn = 0
    /// Changes to drop, once the person confirms (`unsentDialog`). Held here, not
    /// by the banner, which may go away first; a lock closes it, and so does a
    /// change to its vault's warning (`reload`).
    @Tracked var reviewing: UnsentRequest? = nil
    /// The Mac Settings window's banner asked for `reviewing`: its dialog shows there, not on the main window.
    @Tracked var reviewInSettings = false
    struct UnsentRequest {
        let account: String
        let vault: String
        let changes: UnsentChanges
        /// The vault's warning when this was asked for.
        let warning: String
    }
    @Tracked var syncing = false
    /// Item changes still on their way to the server (a slow one holds them up).
    @Tracked var saving = 0
    /// A pull to refresh asked while a sync was running: that one reports being offline.
    @Tracked private var loud = false
    /// A sync asked for by hand (*Sync Now*, a pull to refresh) is running: the Mac says *Syncing…* over the list.
    @Tracked private(set) var syncByHand = false
    /// An item in Recently Deleted to delete for good, once the person confirms.
    @Tracked var purging: ItemSummary? = nil
    /// The item last deleted for good (`ItemRef.id`): the phone's item screen goes back to the list.
    @Tracked var purged: String? = nil
    /// Bumped by every lock: an unlock or sync that awaited across one drops its result.
    @Tracked private(set) var lockGen = 0
    /// The lock generation in which the app was unlocked, or the device owner
    /// passed Face ID / Touch ID or the passcode to add an account from the lock
    /// screen. Only then may a sign-in or signup add an account: whatever opens one
    /// account opens the app's settings too.
    @Tracked private var ownerGen: Int? = nil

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
        core.setSiteIcons(on: UserDefaults.standard.bool(forKey: Prefs.siteIcons)) // off in Rust until the app says
        AppGroup.applyNewExact()
        icons = SiteIcons(core: core)
        known = AppGroup.accounts
        // Kept in the app's own defaults before the extensions needed them.
        if known.isEmpty, let old = UserDefaults.standard.data(forKey: "accounts"), let list = try? JSONDecoder().decode([KnownAccount].self, from: old) {
            known = list
            // `didSet` doesn't run in init: save it before the old copy goes.
            AppGroup.accounts = list
            UserDefaults.standard.removeObject(forKey: "accounts")
        }
        icons.locked = { [weak self] in self?.locked ?? true }
        Guard.start(self)
        #if os(macOS)
        MacDelegate.model = self
        Bridge.shared.start(self)
        SSHAgent.shared.start(self)
        MainWindow.start(self)
        // After the app's scenes are set up: its window is a SwiftUI view of its own.
        DispatchQueue.main.async { QuickAccess.start(self) }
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
        let gone = old.filter { o in !known.contains { $0.id == o.id } }
        if !gone.isEmpty { AutoFillStore.clear() }
        // So do its page and its People.
        for k in gone {
            if nav == .account(k.id) || nav == .people(k.id) { nav = .all }
            if accountPage == .account(k.id) || accountPage == .people(k.id) { accountPage = nil }
        }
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

    /// Something the person came for is done: the moment the rating dialog may follow (UI.md "Rating").
    func wentWell() { rateTurn += 1 }

    /// The toast of what went well is gone: whether the rating dialog may come up now. One answer for each `wentWell`.
    func mayAskToRate() -> Bool {
        guard rateTurn != 0 else { return false }
        rateTurn = 0
        return RatingPrompt.clear && !locked && !onboarding && !settingUp && editor == nil && banner == nil && toast == nil
            && !accounts.contains { $0.plan?.lapsed == true } && RatingPrompt.ask(items: allItems.count)
    }

    /// A code, a key or a link, or a value from Quick Access, which closes by itself. An item's own: `copyValue`.
    @discardableResult
    func copy(_ text: String, what: String) -> Bool {
        let copied = Clipboard.copy(text, seconds: Prefs.clipboard)
        flash(t("{label} copied", ["label": what]))
        return copied
    }

    /// Copy one of an item's values from the main window: with *Minimize after copying* on, the Mac's window then goes,
    /// so the person can paste at once. (An iPhone or iPad app can't minimize itself.) `leave`: not for a press on the
    /// field itself, only for a copy button, menu or shortcut.
    func copyValue(_ text: String, what: String, leave: Bool = true) {
        let copied = copy(text, what: what)
        if copied { wentWell() }
        #if os(macOS)
        if copied, leave, UserDefaults.standard.bool(forKey: Prefs.minimizeAfterCopy) { MainWindow.stepAside() }
        #endif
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
            banner = t("This device couldn't set up unlocking with {name}, so use your password for now. Try turning it off and on again in Settings.", ["name": Biometrics.name ?? Biometrics.fallback])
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
        guard await authenticate(reason: t("Confirm it's you to add an account")) != nil else { return false }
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
        #if os(macOS)
        confirming = true
        defer {
            confirming = false
            Task { try? await Task.sleep(for: .seconds(1)); if !external { lockIfLeft() } }
        }
        #endif
        return await throughPrompt { await authenticate(reason: reason) != nil }
    }

    /// A system prompt (Touch ID, a security key's) may take the Mac app out of the front: that isn't leaving it
    /// ("Immediately" mustn't lock). Left for another app meanwhile, it locks once the caller is done: `lockIfLeft` a
    /// second later, since the app may not be back in front yet the moment a prompt answers. Each prompt goes through
    /// this on its own, since coming back to the front between two of them resets `external`. (On iOS the prompts never
    /// background the app.)
    func throughPrompt<T>(_ work: () async throws -> T) async rethrows -> T {
        #if os(macOS)
        external = true
        defer { external = false }
        #endif
        return try await work()
    }

    /// `keepClipboard`: Quick Access copied something for the app in front.
    func lockIfLeft(keepClipboard: Bool = false) {
        #if os(macOS)
        if UserDefaults.standard.integer(forKey: Prefs.autoLockMinutes) == 0 && !NSApp.isActive { lock(keepClipboard: keepClipboard) }
        #endif
    }

    #if os(macOS)
    /// Does leaving the app now lock it ("Immediately")? Not for a prompt's sake (`external`), nor for the unlock's own,
    /// which takes the front too (`locked` sees to it once open); a sign-in the owner's check allowed ends, though.
    var leavingLocks: Bool {
        UserDefaults.standard.integer(forKey: Prefs.autoLockMinutes) == 0 && !external && !(locked && unlocking && !ownerCheckActive)
    }

    /// `confirmOwner`'s prompt is up, which ends `external` itself: the app coming to the front meanwhile doesn't.
    private(set) var confirming = false
    #endif

    /// The system's prompt is up for `authenticate`.
    private(set) var authenticating = false

    private func authenticate(reason: String) async -> LAContext? {
        authenticating = true
        defer { authenticating = false }
        let ctx = LAContext()
        #if os(iOS)
        ctx.localizedFallbackTitle = t("Use Passcode")
        #else
        let keyboard = Task { await Bridge.keyboardToPrompt() }
        defer { keyboard.cancel() }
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
        guard let ctx = await authenticate(reason: t("Unlock your vaults")) else { return }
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
                errors.append(t("{name} was signed out. Enter its password to sign in again.", ["name": k.name]))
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
                ? t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")
                : t("This device lost its copy of the Secret Key. Remove the account from this device, then sign in to it again with your Emergency Kit."))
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
            banner = t("That sign-in was for another account. Unlock again.")
            return
        }
        // Signed out of just as it opened: nothing of it is kept.
        guard known(k.id) != nil else { return }
        saveSession(r.unlock, for: k)
        if lockedSince(gen) { return }
        reload()
        locked = false
        showProblems()
        Task { await syncAll() }
    }

    func lock(keepClipboard: Bool = false) {
        cancelKeyStep()
        purging = nil
        // The lock screen's sign-in sheet closes too: what the owner's check allowed
        // ends with this lock.
        if settingUp && !onboarding || ownerCheckActive {
            settingUp = false
            addAborted += 1
        }
        lockGen += 1
        accountPage = nil
        reviewing = nil
        // A finished import's report goes with its sheet; one still running says how it went after the unlock.
        if importRun?.finished == true { importRun = nil }
        if banner == bannerUnsent?.text { banner = nil }
        bannerUnsent = nil
        closeCore()
        EmergencyKit.dismissPrint()
        if !keepClipboard { Clipboard.clear() }
        AppModel.wipeTemporary()
        icons.clear()
        accounts = []
        items = []
        forgetPosition()
        allItems = []
        vaults = []
        watch = []
        dismissed = []
        duplicates = []
        reused = []
        (breachCounted, sitesKnown) = (false, false)
        kinds = []
        tagCounts = []
        inbox = [:]
        approvals = [:]
        agents = [:]
        verifiedAgents = []
        Approvals.clear()
        selection = nil
        openVersion = nil
        endSelection(keepOne: false)
        // Whatever search field had the keyboard is gone.
        searching = false
        moving = nil
        tagAsk = nil
        dragging = nil
        searchHeld = false
        editor = nil
        holding = []
        toast = nil
        rateTurn = 0
        #if os(macOS)
        // Now, not once `locked` is seen to change: Quick Access opened by the very shortcut that found the idle time over
        // (`QuickAccess.show`) stays open, locked.
        QuickAccess.shared?.hide()
        #endif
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
        if gen != lockGen, locked { banner = t("Plaintext locked before the account was ready. Enter its password to open it.") }
        return true
    }

    /// Forget an account this device can't open any more (its Secret Key is
    /// gone). Its sealed copies stay, with any edits that never synced: signing
    /// in again with the Emergency Kit picks them up.
    func removeFromDevice(_ id: String) {
        guard let k = known(id) else { return }
        known.removeAll { $0.id == id }
        if known.isEmpty { resetPrefs() }
        Keychain.forget(k)
    }

    /// The last account left: the settings go back to their defaults, website icons (on) in Rust too.
    private func resetPrefs() {
        Prefs.reset()
        core.setSiteIcons(on: true)
        icons.clear()
    }

    /// Settings' *Website icons*: off deletes every account's icons fetched so far and asks no site again.
    func useSiteIcons(_ on: Bool) {
        core.setSiteIcons(on: on)
        icons.clear()
    }

    /// `deleted`: the core deleted the account and its copies already, so the server has nothing left to end.
    func signOut(_ id: String, deleted: Bool = false) {
        guard let k = known(id) else { return }
        let wasOpen = account(id) != nil
        known.removeAll { $0.id == id }
        if known.isEmpty { resetPrefs() }
        inbox[id] = nil
        heldWarnings.removeAll { $0.account == id }
        setApprovals(id, [])
        approvals[id] = nil
        agents[id] = nil
        verifiedAgents = verifiedAgents.filter { !$0.hasPrefix("\(id)/") }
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
        let found = core.watchtower()
        (watch, dismissed, duplicates, reused, sitesKnown) = (found.items, found.dismissed, found.duplicates, found.reused, found.sitesKnown)
        allItems = core.items(account: nil, vault: nil, query: "", archived: false)
        (kinds, tagCounts) = AppModel.kindsAndTags(allItems, order: itemKinds().map(\.id))
        // The last item of a kind or with a tag gone: back to every item (which reloads). Not while every account is
        // locked: the list is there again after the unlock.
        switch accounts.isEmpty ? nil : nav {
        case .kind(let k)? where !kinds.contains(where: { $0.name == k }): nav = .all; return
        case .tag(let t)? where !tagCounts.contains(where: { $0.name == t }): nav = .all; return
        case .nearby? where !hasPlaces: nav = .all; return
        // A vault left, or its account signed out of.
        case .vault(let a, let v)? where vault(account: a, id: v) == nil: nav = .all; return
        // Signed out, or its session ended under its People.
        case .account(let a)? where known(a) == nil: nav = .all; return
        case .people(let a)? where account(a) == nil: nav = .all; return
        // Unlocked again with it open.
        case .nearby? where locator.state == .off: findNearby()
        default: break
        }
        requery()
        reloads &+= 1
        // Kept until its account opens.
        let said = heldWarnings.filter { account($0.account) != nil }
        if !said.isEmpty {
            heldWarnings.removeAll { account($0.account) != nil }
            banner = said.map(\.text).joined(separator: " ")
        }
        refreshAutoFill()
        if !accounts.isEmpty { Prefs.shareWithExtensions() }
    }

    /// Every item outside Archive and Recently Deleted as `reload` last read them, and by key: an empty search and
    /// `summary` use them rather than read (and copy over from Rust) every item again on each search key.
    @Tracked private(set) var allItems: [ItemSummary] = [] { didSet { allByKey = Dictionary(allItems.map { ($0.key, $0) }) { a, _ in a } } }
    @Tracked private var allByKey: [String: ItemSummary] = [:]

    /// Whether an item has a location Nearby could find it by: without one, no list offers Nearby.
    var hasPlaces: Bool { allItems.contains(where: \.placed) }

    /// Look (again) for what's near this device, for the list that shows it.
    func findNearby() {
        guard !listHidden else { return }
        locator.find { [weak self] state in
            guard let self else { return }
            here = if case .found(let lat, let lon, let accuracy) = state { (lat, lon, accuracy) } else { nil }
            requery()
        }
        // Until it answers, what was near last time stays.
        requery()
    }

    private func forgetPosition() {
        locator.stop()
        (here, distances) = (nil, [:])
    }

    private func nearbyItems() -> [ItemSummary] {
        guard let here else { distances = [:]; return [] }
        let near = core.nearby(lat: here.lat, lon: here.lon, accuracy: here.accuracy, query: query)
        distances = Dictionary(near.map { ($0.item.key, $0.meters) }) { a, _ in a }
        return near.map(\.item)
    }

    /// Re-read the list alone, for the search typed: nothing else `reload` reads changes with it.
    func requery() {
        let live = { [self] in query.isEmpty ? allItems : core.items(account: nil, vault: nil, query: query, archived: false) }
        var list: [ItemSummary]
        switch nav ?? .all {
        case .vault(let a, let v): list = core.items(account: a, vault: v, query: query, archived: false)
        case .archive: list = core.items(account: nil, vault: nil, query: query, archived: true)
        case .trash: list = core.trashedItems(query: query)
        case .favorites: list = live().filter(\.favorite)
        case .nearby: list = nearbyItems()
        case .kind(let k): list = live().filter { $0.kind == k }
        case .tag(let t): list = live().filter { $0.tags.contains(t) }
        default: list = live()
        }
        if UserDefaults.standard.bool(forKey: Prefs.sortRecent), nav != .trash, nav != .nearby { list.sort { $0.updated > $1.updated } }
        items = list
        // Picked items the list no longer shows (deleted, moved, not matching the search) aren't acted on.
        if !picked.isEmpty {
            let shown = Set(list.map(\.key))
            let left = picked.intersection(shown)
            if left != picked { picked = left }
            if !selecting && picked.count < 2 { (selection, picked) = (picked.first, []) }
        }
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

    @Tracked private var autoFillStale = false

    /// Inbox entries saved or dismissed here: gone from the server, so a sync that
    /// started before can't bring them back.
    @Tracked var droppedInbox = Set<String>()

    /// `quiet` leaves out being offline, which the automatic syncs run into
    /// all the time; a pull to refresh says so.
    func syncAll(quiet: Bool = true) async {
        guard !locked else { return }
        if !quiet { loud = true; syncByHand = true }
        guard !syncing else { return }
        syncing = true
        // Only a sync that began before a drop can bring its entry back; this one asks the server afresh.
        droppedInbox.removeAll()
        defer { (syncing, loud, syncByHand) = (false, false, false) }
        let ids = accounts.map(\.id)
        let (gen, n) = (lockGen, answers)
        var firstError: Error?
        await withTaskGroup(of: (String, Error?, [InboxEntry]?, [AgentApproval]?).self) { g in
            for id in ids {
                g.addTask { [core] in
                    await Task.detached {
                        do {
                            try core.sync(account: id)
                            return (id, nil, try? core.inbox(account: id), try? core.approvals(account: id))
                        } catch {
                            return (id, error, nil, nil)
                        }
                    }.value
                }
            }
            for await (id, err, box, waiting) in g {
                // Locked meanwhile: keep nothing decrypted.
                if gen != lockGen { continue }
                if let box { inbox[id] = box.filter { !droppedInbox.contains($0.id) } }
                // Not when one was answered meanwhile: read before the answer, it could bring the session back.
                if let waiting, answers == n, account(id) != nil { setApprovals(id, waiting.filter { !droppedInbox.contains($0.id) }) }
                if let err, !(err is CancellationError) {
                    if case PlaintextError.Network = err, !loud { continue }
                    if case PlaintextError.Locked = err { continue }
                    if case PlaintextError.SignedOut = err, let k = known(id) {
                        // Keep this device's copies: they hold the rollback guard and pins.
                        Keychain.forget(k, sessionOnly: true)
                        core.forget(account: id)
                        inbox[id] = nil
                        setApprovals(id, [])
                        approvals[id] = nil
                        agents[id] = nil
                        verifiedAgents = verifiedAgents.filter { !$0.hasPrefix("\(id)/") }
                        // Named: a biometric unlock opens every account before this sync finds which one was signed out.
                        firstError = firstError ?? PlaintextError.SignedOut(message: t("{name} was signed out. Enter its password to sign in again.", ["name": k.name]))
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
            flash(r.check.name.map { r.deletes ? t("Deleted {name}", ["name": vaultName($0)]) : t("Left {name}", ["name": vaultName($0)]) } ?? t("Left the vault"))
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
            flash(n == 0 ? t("Nothing was left to drop") : t("Dropped {n} unsent changes", n: Int(n)))
        } catch {
            if lockedSince(gen) { return }
            reload()
            show(error)
        }
    }

    /// The client's text can end with a CLI hint; the app has its own Verify screen and Leave action.
    /// Looked up like `errorText`: one with a value in it (most name a vault) stays English.
    func problemText(_ p: String) -> String { t(capitalized(p.components(separatedBy: " (plaintext ").first ?? p)) }

    private func capitalized(_ s: String) -> String { s.prefix(1).uppercased() + s.dropFirst() }

    /// An item's secondary line, with its vault when there are several.
    func secondary(_ i: ItemSummary) -> String {
        guard accounts.count > 1 || vaults.count > 1 else { return i.subtitle }
        return [i.subtitle, i.vaultName.isEmpty ? "" : vaultName(i.vaultName)].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// What reads the same under each account names it to VoiceOver when there are several.
    func named(_ label: String, _ k: KnownAccount) -> String { known.count > 1 ? label + ", " + k.name : label }

    var navTitle: String {
        switch nav ?? .all {
        case .all: return t("All items")
        case .favorites: return t("Favorites")
        case .nearby: return t("Nearby")
        case .archive: return t("Archive")
        case .trash: return t("Recently Deleted")
        case .vault(let a, let v): return vault(account: a, id: v).map { vaultName($0.name) } ?? t("Vault")
        case .kind(let k): return kindPlural(k)
        case .tag(let t): return "#\(t)"
        default: return t("Items")
        }
    }

    /// What the Inbox's badge counts: entries that can be acted on (an unreadable one has no id) and waiting sessions.
    var inboxCount: Int { inbox.values.reduce(0) { $0 + $1.filter { !$0.id.isEmpty }.count } + approvals.values.reduce(0) { $0 + $1.count } }

    /// Sessions answered or found gone here, counted: a read of the waiting sessions from before one is dropped.
    @Tracked private var answers = 0

    /// An agent's session waits for its owner, who may be in another app (a terminal running it, say): `Guard` reads
    /// the waiting sessions about every 30 seconds while unlocked, one small request per account.
    func pollApprovals() {
        // Not while one still waits for an answer (offline, say): they'd pile up.
        guard !locked, !polling else { return }
        polling = true
        let (gen, ids, n) = (lockGen, accounts.map(\.id), answers)
        Task {
            defer { polling = false }
            let read = await Task.detached { [core] in ids.map { id in (id, try? core.approvals(account: id)) } }.value
            guard gen == lockGen, !locked, answers == n else { return }
            for (id, l) in read { if let l, account(id) != nil { setApprovals(id, l.filter { !droppedInbox.contains($0.id) }) } }
        }
    }

    @Tracked private var polling = false

    /// An account's waiting sessions as just read: a new one is also a notification, one gone is taken away.
    private func setApprovals(_ account: String, _ now: [AgentApproval]) {
        let was = approvals[account] ?? []
        if was == now { return }
        approvals[account] = now
        for a in now where !was.contains(where: { $0.id == a.id }) { Approvals.post(a) }
        Approvals.withdraw(was.filter { w in !now.contains { $0.id == w.id } }.map(\.id))
        // Also with the Mac's window closed, where nothing else is watching the count.
        updateBadge()
    }

    /// Whether session `id` still waits in some account's Inbox.
    func waiting(_ id: String) -> Bool { approvals.values.contains { $0.contains { $0.id == id } } }

    /// An entry saved, dismissed or answered here: off the Inbox now, not after a sync (one already running returns at once).
    func dropInbox(_ account: String, _ id: String) {
        droppedInbox.insert(id)
        inbox[account]?.removeAll { $0.id == id }
    }

    /// A session answered here (`answered`) or found gone: off the Inbox now, not after the next read. One gone may
    /// come back, as the same request, while the agent still asks.
    func dropApproval(_ account: String, _ id: String, answered: Bool) {
        answers += 1
        if answered { droppedInbox.insert(id) }
        setApprovals(account, (approvals[account] ?? []).filter { $0.id != id })
    }

    /// Your agents this device has verified, as "account/name" (`loadAgents`): only those can be given a vault, since
    /// the server alone could list a stranger as yours.
    @Tracked var verifiedAgents = Set<String>()
    /// Agent and Inbox work still running, by what it's on ("agent/account/name", "approval/account/id").
    @Tracked var working = [String: String]()
    @Tracked private var agentReads = 0

    /// Read every account's agents again; one that fails keeps what it showed, and says why unless `quiet`. A read that
    /// a newer one overtook keeps nothing, so it can't bring back what that one no longer has.
    func loadAgents(quiet: Bool = false) async {
        let gen = lockGen
        agentReads += 1
        let r = agentReads
        for a in accounts {
            do {
                let id = a.id
                let (l, ok) = try await call { app in
                    let l = try app.agents(account: id)
                    return (l, Set(l.filter { app.isVerified(account: id, username: $0.name) }.map { "\(id)/\($0.name)" }))
                }
                guard gen == lockGen, r == agentReads else { return }
                guard account(id) != nil else { continue }
                agents[id] = l
                verifiedAgents = verifiedAgents.filter { !$0.hasPrefix("\(id)/") }.union(ok)
            } catch { if !quiet { show(error) } }
        }
    }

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

    /// The vault the list shows, when you can add to it: Import goes there (*Import into Work…*).
    var importTarget: (String, String)? {
        if case .vault(let a, let v)? = nav, let vi = vault(account: a, id: v), let r = vi.role, r != .reader { return (a, v) }
        return nil
    }

    /// `title`: a search that found nothing starts one with the search as its title.
    func newItem(kind: String = "login", title: String = "") {
        guard let (a, v) = newItemTarget() else {
            banner = t("There's no vault you can add items to yet.")
            return
        }
        var data = itemTemplate(kind: kind)
        if !title.isEmpty { data.title = title }
        if kind == "login" || kind == "password" {
            data.password = generateFor(.item, prefill: true)
        }
        editor = EditorRequest(account: a, vault: v, item: nil, data: data)
    }

    func edit(_ ref: ItemRef) {
        guard let data = try? core.item(account: ref.account, vault: ref.vault, id: ref.item) else { return }
        editor = EditorRequest(account: ref.account, vault: ref.vault, item: ref.item, data: data)
    }

    /// Selects an item that was just saved, moved or picked. On the Mac it's brought into the list first (the search
    /// cleared, else All items), so the item pane beside it shows it (UI.md "Desktop selection").
    func open(_ id: String) {
        #if os(macOS)
        if !items.contains(where: { $0.key == id }) { query = "" }
        if !items.contains(where: { $0.key == id }) { nav = .all }
        #endif
        selection = id
    }

    /// Shows an item wherever it is, Archive and Recently Deleted included, in the list that has it.
    func show(item s: ItemSummary) {
        endSelection(keepOne: false)
        if !(navIsList || nav == .trash) || !items.contains(where: { $0.key == s.key }) {
            query = ""
            nav = s.trashed > 0 ? .trash : s.archived ? .archive : .all
        }
        selection = s.key
        showItems = true
    }

    /// An item link was opened (`onOpenURL`): any page or program can do that, so all it does is show the item, after the
    /// unlock when locked. Or a one-time code's, which asks for the login it goes in and is saved only by the editor.
    func openLink(_ link: String) {
        if codeSetup(link: link) != nil { return itemLink = link }
        if link.lowercased().hasPrefix("otpauth:") { return banner = t("That isn't a one-time code setup.") }
        if case .invalid = core.openItemLink(link: link) { return banner = t("That isn’t a link to an item in Plaintext.") }
        itemLink = link
    }

    func dropLink() {
        itemLink = nil
        linkFound = false
    }

    /// Shows `itemLink`'s item. An open editor is asked to close first (`ItemEditor`), and nothing is for an item that
    /// isn't here.
    func followLink() {
        guard let link = itemLink, !locked, holding.isEmpty, !finding else { return }
        if codeSetup(link: link) != nil {
            guard editor == nil else { return linkFound = true }
            dropLink()
            Task { editor = EditorRequest(account: "", vault: "", item: nil, data: itemTemplate(kind: "login"), code: link) }
            return
        }
        if case .found(let s) = core.openItemLink(link: link) {
            guard editor == nil else { return linkFound = true }
            dropLink()
            Task { show(item: s) }
            return
        }
        finding = true
        Task {
            // It may be newer than what this device has.
            while syncing { try? await Task.sleep(for: .milliseconds(100)) }
            await syncAll()
            finding = false
            // Locked meanwhile: after the unlock.
            guard !locked else { return }
            // Another link opened meanwhile is looked for in turn.
            if itemLink == link, case .unknown = core.openItemLink(link: link) {
                dropLink()
                return banner = t("That link’s item isn’t in your vaults here. It may have been deleted or moved, or its vault isn’t shared with you.")
            }
            followLink()
        }
    }

    /// What the editor opens with for a code's `link`: the login picked, or with none a new one. Nil when there's nothing
    /// to edit: the login has this very code already, say.
    func addCode(_ link: String, to s: ItemSummary?) -> EditorRequest? {
        guard let s else {
            guard let (a, v) = newItemTarget(), let setup = codeSetup(link: link) else {
                editor = nil
                banner = t("There's no vault you can add items to yet.")
                return nil
            }
            let blank = itemTemplate(kind: "login")
            var data = blank
            (data.title, data.username, data.totp) = (setup.issuer, setup.account, link)
            return EditorRequest(account: a, vault: v, item: nil, data: data, newId: newItemId(), original: blank)
        }
        guard let had = try? core.item(account: s.accountId, vault: s.vaultId, id: s.id) else { return nil }
        show(item: s) // what the save goes back to, with the code to type into the site
        guard had.totp != link else {
            editor = nil
            flash(t("Already saved in Plaintext"))
            return nil
        }
        var data = had
        data.totp = link
        let replaces = !had.totp.trimmingCharacters(in: .whitespaces).isEmpty
        return EditorRequest(account: s.accountId, vault: s.vaultId, item: s.id, data: data, original: had,
                             error: replaces ? t("This login already has a one-time code. Saving replaces it.") : nil)
    }

    /// Link another item of the same vault to this one, or take the link off.
    func setRelated(_ ref: ItemRef, _ other: ItemSummary, _ on: Bool) {
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                try await call { try $0.setRelated(account: ref.account, vault: ref.vault, id: ref.item, others: [other.id], on: on) }
                reload()
            } catch { show(error) }
        }
    }

    /// The list's items in the order it shows them: Favorites first in All items without a search.
    var shownKeys: [String] {
        guard nav == .all && query.isEmpty else { return items.map(\.key) }
        return items.filter(\.favorite).map(\.key) + items.filter { !$0.favorite }.map(\.key)
    }

    func summary(_ key: String?) -> ItemSummary? {
        guard let key else { return nil }
        // The reload's copy first: what reads it (the item pane, the menu bar) isn't redrawn for each search key.
        return allByKey[key] ?? items.first { $0.key == key } ?? core.items(account: nil, vault: nil, query: "", archived: false).first { $0.key == key }
            ?? core.items(account: nil, vault: nil, query: "", archived: true).first { $0.key == key }
            ?? core.trashedItems(query: "").first { $0.key == key }
    }

    /// Items whose favorite/archive change is on its way: both flags go together, so a second
    /// tap before the first reloads would send a stale one and undo it.
    @Tracked var flagging = Set<String>()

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
                flash(t("Moved {title} to Recently Deleted", ["title": title.isEmpty ? t("Untitled") : title]), icon: "trash", undo: { [weak self] in self?.restore(ref) })
            } catch { show(error) }
        }
    }

    /// An earlier version's fields, found by when it was saved; nil once it's gone (dropped by the cap) or unreadable.
    func version(_ v: OpenVersion) -> ItemData? {
        try? core.itemVersionAt(account: v.ref.account, vault: v.ref.vault, id: v.ref.item, updated: v.at)
    }

    /// Items whose earlier version is being restored: once at a time, also after going back and opening it again.
    @Tracked var restoring = Set<String>()

    /// Dismiss a Watchtower finding on an item (`ids`: a group of copies in its vault) on every device, with Undo on the
    /// toast, or show it again (UI.md "Watchtower" → Dismissing). It makes no new version.
    func dismiss(_ finding: Finding, _ ref: ItemRef, ids: [String]? = nil, title: String, _ on: Bool) {
        let gen = lockGen
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                try await call { try $0.setDismissed(account: ref.account, vault: ref.vault, ids: ids ?? [ref.item], finding: finding, dismissed: on) }
                guard gen == lockGen else { return }
                reload()
                let name = ["title": title.isEmpty ? t("Untitled") : title]
                if on {
                    flash(finding == .noTwoFactor ? t("Stopped suggesting two-factor for {title}", name) : t("Dismissed for {title}", name),
                          undo: { [weak self] in self?.dismiss(finding, ref, ids: ids, title: title, false) })
                }
            } catch { show(error) }
        }
    }

    /// What merging `refs` (a group of copies, or the selection) would do, to ask which one to keep; nil when there
    /// aren't two of them here any more.
    func merging(_ refs: [ItemRef]) -> Merging? {
        let p = core.mergePreview(items: refs.map(AppModel.key))
        return p.rows.count > 1 ? Merging(rows: p.rows, passwordsDiffer: p.passwordsDiffer) : nil
    }

    /// Why the selection can't be merged into one item, if it can't.
    func mergeOff(_ refs: [ItemRef]) -> String? {
        if let r = refs.first(where: { !canEdit($0) }) {
            return t("You can only view {vault}, so its items can’t be merged.", ["vault": vaultName(vault(r)?.name ?? "")])
        }
        let refs = Set(refs)
        return Set(items.filter { refs.contains($0.ref) }.map(\.kind)).count > 1 ? t("Only items of the same type can be merged.") : nil
    }

    /// Make one item of several: `keep` gets everything the others have that it doesn't, and they go to Recently
    /// Deleted. Throws when it couldn't, with the others where they were. With `opens` it's then the one selected.
    func merge(_ others: [ItemSummary], into keep: ItemSummary, opens: Bool) async throws {
        let gen = lockGen
        saving += 1
        defer { saving -= 1 }
        let results = try await call { try $0.mergeBatch(keep: AppModel.key(keep.ref), others: others.map { AppModel.key($0.ref) }) }
        guard gen == lockGen else { return }
        if picked.contains(keep.key) {
            endSelection(keepOne: false)
            if opens { selection = keep.key }
        }
        reload()
        let title = keep.title.isEmpty ? t("Untitled") : keep.title
        let stayed = zip(others, results).compactMap { o, r in r.error.map { t("{title}: {error}", ["title": o.title.isEmpty ? t("Untitled") : o.title, "error": t($0)]) } }
        if stayed.isEmpty { flash(t("Merged into {title}", ["title": title])) }
        else { banner = t("Merged into {title}, but {n} items stayed where they were: {failures}", n: stayed.count, ["title": title, "failures": stayed.joined(separator: "; ")]) }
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

    // MARK: Many items

    /// The selection bound to a list: several picked, or the one item open. A click picks one, ⌘-click and ⇧-click (or
    /// *Select*'s taps) several; Recently Deleted's list picks one at a time.
    var listSelection: Binding<Set<String>> {
        Binding(reading: { [unowned self] in selecting || picked.count > 1 ? picked : Set([selection].compactMap { $0 }) }, set: { [unowned self] s in
            defer { settling = false }
            if settling, s.isEmpty { return }
            (selection, picked) = AppModel.pick(s, selecting: selecting, oneAtATime: nav == .trash, open: selection)
        })
    }

    /// What a list's new selection `s` opens and picks: while selecting, every one; else one opens, and several are
    /// picked with none open, except in a list that picks one at a time (the one just added opens).
    nonisolated static func pick(_ s: Set<String>, selecting: Bool, oneAtATime: Bool, open: String?) -> (String?, Set<String>) {
        if selecting { return (open, s) }
        if s.count < 2 { return (s.first, []) }
        // (A range or Select All: the open one stays.)
        if oneAtATime { let added = s.subtracting([open].compactMap { $0 }); return (added.count == 1 ? added.first : open ?? s.first, []) }
        return (nil, s)
    }

    /// Back to one item (`keepOne`: the first picked in the list's order), or to none.
    func endSelection(keepOne: Bool = true) {
        // (In the order the list shows them: in All items, Favorites first.)
        if keepOne, !picked.isEmpty, selection == nil, !selecting { selection = shownKeys.first { picked.contains($0) } }
        selecting = false
        if !picked.isEmpty { picked = [] }
    }

    /// The picked items, in the list's order.
    var pickedRefs: [ItemRef] { items.filter { picked.contains($0.key) }.map(\.ref) }

    /// The items a row's drag carries: the whole selection when the row is part of it.
    func dragRefs(_ s: ItemSummary) -> [ItemRef] { picked.contains(s.key) ? pickedRefs : [s.ref] }

    /// The sidebar shows an item list that selects many (not Recently Deleted, Watchtower or a page).
    var navIsList: Bool {
        switch nav ?? .all {
        case .trash, .watchtower, .inbox, .agents, .vaults, .account, .people, .settings: return false
        default: return true
        }
    }

    /// Every item the list shows (after a search, the matches): ⌘A, *Select All*. On a touch screen it's *Select*'s.
    func selectAll(touch: Bool) {
        guard navIsList, !items.isEmpty else { return }
        picked = Set(items.map(\.key))
        if touch { selecting = true }
        if !selecting { selection = nil }
    }

    /// A row's drag starts: the items it carries (the row, or the selection it's part of) are kept here, and the drag
    /// carries a token for them in `dragType` (other apps get the title, or how many, as text).
    func startDrag(_ s: ItemSummary) -> NSItemProvider {
        let refs = dragRefs(s)
        let token = UUID().uuidString
        dragging = (token, refs)
        let p = NSItemProvider(object: (refs.count == 1 ? (s.title.isEmpty ? t("Untitled") : s.title) : t("{n} items", n: refs.count)) as NSString)
        p.registerDataRepresentation(forTypeIdentifier: AppModel.dragType, visibility: .ownProcess) { done in
            done(Data(token.utf8), nil)
            return nil
        }
        return p
    }

    /// A drag dropped onto a sidebar vault: one item moves as *Move to vault…* moves it (a toast), several through
    /// the batched move with its progress. Only this app's drag that started last, by its token.
    func drop(_ providers: [NSItemProvider], on v: VaultInfo) -> Bool {
        guard let d = dragging, canTake(v, d.refs), let p = providers.first(where: { $0.hasItemConformingToTypeIdentifier(AppModel.dragType) }) else { return false }
        _ = p.loadDataRepresentation(forTypeIdentifier: AppModel.dragType) { data, _ in
            let token = data.map { String(decoding: $0, as: UTF8.self) }
            Task { @MainActor [weak self] in
                guard let self, token == d.token, self.dragging?.token == d.token else { return }
                self.dragging = nil
                if d.refs.count == 1 {
                    do { try await self.moveOne(d.refs[0], to: v) } catch { self.show(error) }
                } else {
                    self.moveMany(d.refs, to: v)
                }
            }
        }
        return true
    }

    /// Vaults several items can go to: ones you can write to, but not one they're all in already.
    func canTake(_ v: VaultInfo, _ refs: [ItemRef]) -> Bool {
        v.role.map { $0 != .reader } == true && !refs.isEmpty && !refs.allSatisfy { $0.vault == v.id }
    }

    /// Delete the selection at once (`trash_batch`: one pull and one push per vault), with one Undo for all of them.
    func deleteMany(_ refs: [ItemRef]) {
        guard !refs.isEmpty, !deleting else { return }
        deleting = true
        let gen = lockGen
        Task {
            saving += 1
            defer { saving -= 1; deleting = false }
            let results = (try? await call { $0.trashBatch(items: refs.map(AppModel.key), trashed: true) }) ?? []
            // Locked meanwhile: nothing to show.
            guard gen == lockGen else { return }
            endSelection()
            let done = zip(refs, results).filter { $0.1.error == nil }.map(\.0)
            if let s = selection, done.contains(where: { $0.id == s }) { selection = nil }
            reload()
            if let e = results.lazy.compactMap(\.error).first {
                banner = t("{n} items couldn't be deleted: {error}", n: refs.count - done.count, ["error": t(e)])
            }
            if !done.isEmpty {
                flash(t("Moved {n} items to Recently Deleted", n: done.count), icon: "trash", undo: { [weak self] in
                    guard let self else { return }
                    let gen = self.lockGen
                    Task {
                        self.saving += 1
                        defer { self.saving -= 1 }
                        // All in one go; the first failure goes on the banner. Locked meanwhile: nothing to show.
                        let back = (try? await self.call { $0.trashBatch(items: done.map(AppModel.key), trashed: false) }) ?? []
                        guard gen == self.lockGen else { return }
                        self.reload()
                        if let e = back.lazy.compactMap(\.error).first { self.banner = t(e) }
                    }
                })
            }
        }
    }

    /// Move one item to another vault (Move to vault…, a drag onto the sidebar): it stays selected there.
    func moveOne(_ ref: ItemRef, to v: VaultInfo) async throws {
        let id = try await call { try $0.moveItem(account: ref.account, vault: ref.vault, id: ref.item, toAccount: v.accountId, toVault: v.id) }
        reload()
        if selection == ref.id { open(ItemRef(account: v.accountId, vault: v.id, item: id).id) }
        flash(t("Moved to {vault}", ["vault": vaultName(v.name)]))
    }

    /// Move several items to `to` at once (`move_batch`: a few requests however many, each one's attachments
    /// re-encrypted for the new vault), with its progress in `moving`. Ones already there are skipped, ones in a vault
    /// you can only view fail, and the ones that fail are listed while the rest stay moved. One batch at a time.
    func moveMany(_ refs: [ItemRef], to: VaultInfo) {
        guard !refs.isEmpty else { return }
        if let m = moving, m.result == nil { flash(t("Still moving the last items")); return }
        let name = vaultName(to.name)
        let titles = Dictionary(items.map { ($0.ref, $0.title) }, uniquingKeysWith: { a, _ in a })
        func title(_ r: ItemRef) -> String { titles[r].flatMap { $0.isEmpty ? nil : $0 } ?? t("Untitled") }
        var skipped = 0
        var failed: [String] = []
        var work: [ItemRef] = []
        for r in refs {
            // The vault itself, through whichever of your accounts it's shared with.
            if r.vault == to.id { skipped += 1 }
            else if !canEdit(r) { failed.append(t("{title}: you can only view its vault.", ["title": title(r)])) }
            else { work.append(r) }
        }
        let m = Moving(name: name, count: work.count)
        moving = m
        let gen = lockGen
        Task {
            // Whatever happens, a sheet left showing progress goes.
            defer { if moving === m && m.result == nil { moving = nil } }
            let listener = MoveProgress(m)
            let results = work.isEmpty ? [] : ((try? await call { $0.moveBatch(items: work.map(AppModel.key), toAccount: to.accountId, toVault: to.id, listener: listener) }) ?? [])
            var moved = 0, cut = 0
            for (r, res) in zip(work, results) {
                guard let e = res.error else { moved += 1; continue }
                if res.locked { cut += 1 }
                failed.append(t("{title}: {error}", ["title": title(r), "error": t(e)]))
            }
            // Locked meanwhile: said after the unlock. The ones it had already copied finish moving with the unlock's sync.
            guard gen == lockGen else {
                if moved > 0 || cut > 0, known(to.accountId) != nil {
                    let said = t("Plaintext locked while moving {n} items to {name}, with {moved} moved. Any it had already copied there finish moving now; the rest stayed where they were.", n: refs.count, ["name": name, "moved": moved])
                    if locked || account(to.accountId) == nil { hold(to.accountId, said) } else { reload(); banner = said }
                }
                return
            }
            // Not a selection started meanwhile (Close leaves the move running).
            if picked.isEmpty || !picked.isDisjoint(with: refs.map(\.id)) { endSelection() }
            // The open item moved: it isn't where it was any more.
            if let s = selection, zip(work, results).contains(where: { $0.0.id == s && $0.1.error == nil }) { selection = nil }
            reload()
            if !m.shown {
                // Closed meanwhile: said where it can be seen.
                if moved > 0 { flash(t("Moved {n} items to {name}", n: moved, ["name": name])) }
                if !failed.isEmpty { banner = t("{n} items couldn't be moved to {name}: {failures}", n: failed.count, ["name": name, "failures": failed.joined(separator: "; ")]) }
                moving = nil
                return
            }
            // Whole sentences, one after another.
            m.result = [
                moved == 0 && failed.isEmpty ? t("They were all in {name} already.", ["name": name]) : t("Moved {n} items to {name}.", n: moved, ["name": name]),
                skipped > 0 && (moved > 0 || !failed.isEmpty) ? t("{n} items were already there.", n: skipped) : nil,
                failed.isEmpty ? nil : t("{n} items couldn't be moved:", n: failed.count),
            ].compactMap { $0 }.joined(separator: " ")
            m.failures = failed
        }
    }

    /// The move's sheet closes: a finished move goes, one on its way keeps running and says how it went in a toast.
    func closeMoving() {
        guard let m = moving else { return }
        // The sheet goes either way: its binding reads `shown` through this model.
        if m.result != nil { moving = nil } else { m.shown = false }
    }

    /// Rename a tag (or take it off, `to` nil) on every item that has it, archived ones too, in every account and vault
    /// you can edit (`retag`). The list showing the tag follows it to its new name.
    func retag(_ from: String, to: String?) {
        let gen = lockGen
        let target = to?.trimmingCharacters(in: .whitespaces)
        Task {
            saving += 1
            defer { saving -= 1 }
            do {
                let r = try await call { try $0.retag(from: from, to: target) }
                guard gen == lockGen else { return }
                let n = Int(r.items)
                // (Not when nothing changed: the old name is still there.)
                // (Setting it reloads.)
                if let target, n > 0, nav == .tag(from) { nav = .tag(target) } else { reload() }
                if n > 0 { flash(target != nil ? t("Renamed the tag on {n} items", n: n) : t("Took the tag off {n} items", n: n)) }
                func names(_ l: [String]) -> String { l.map(vaultName).joined(separator: ", ") }
                // One banner for both, so neither hides the other.
                let said = [
                    r.failed.isEmpty ? nil : t("The tag changed on this device, but {vaults} didn't take it yet. The next sync tries again.", ["vaults": names(r.failed)]),
                    r.skipped.isEmpty ? nil : t("You can only view {vaults}, so the items there keep the tag.", ["vaults": names(r.skipped)]),
                ].compactMap { $0 }
                if !said.isEmpty { banner = said.joined(separator: " ") }
            } catch {
                // Locked meanwhile: nothing shows over the lock screen. Otherwise some vaults may have changed before the error.
                guard gen == lockGen else { return }
                reload()
                show(error)
            }
        }
    }

    nonisolated static func key(_ r: ItemRef) -> ItemKey { ItemKey(account: r.account, vault: r.vault, id: r.item) }

    /// The sidebar's kinds and tags, from the items outside Archive, each with how many: kinds in `order` (the core's
    /// `item_kinds`, a newer one last), tags by name whatever their case.
    nonisolated static func kindsAndTags(_ items: [ItemSummary], order: [String]) -> ([Count], [Count]) {
        var kinds: [String: Int] = [:], tags: [String: Int] = [:], icons: [String: String] = [:]
        for i in items {
            kinds[i.kind, default: 0] += 1
            if !i.icon.isEmpty, !order.contains(i.kind), icons[i.kind] == nil { icons[i.kind] = i.icon }
            for t in i.tags { tags[t, default: 0] += 1 }
        }
        let at = { (k: String) in order.firstIndex(of: k) ?? Int.max }
        return (kinds.map { Count(name: $0.key, n: $0.value, icon: icons[$0.key] ?? "") }.sorted { (at($0.name), $0.name) < (at($1.name), $1.name) },
                tags.map { Count(name: $0.key, n: $0.value) }.sorted { ($0.name.lowercased(), $0.name) < ($1.name.lowercased(), $1.name) })
    }

    /// Copy one field of an item from a list row or a shortcut, or from Quick Access (`quick`).
    func copyField(_ ref: ItemRef, _ which: String, quick: Bool = false) {
        guard let d = try? core.item(account: ref.account, vault: ref.vault, id: ref.item) else { return }
        copyFrom(d, which, quick: quick)
    }

    /// The copy shortcuts: from what's shown, the selected item or an earlier version of it open in its place.
    func copyShown(_ which: String) {
        guard let s = summary(selection) else { return }
        if let v = openVersion, v.ref == s.ref {
            if let d = version(v) { copyFrom(d, which) }
        } else {
            copyField(s.ref, which)
        }
    }

    private func copyFrom(_ d: ItemData, _ which: String, quick: Bool = false) {
        let put = { (text: String, what: String) in
            if quick { self.copy(text, what: what) } else { self.copyValue(text, what: what) }
        }
        switch which {
        case "username": if !d.username.isEmpty { put(d.username, t("Username")) }
        case "totp":
            if let c = totpCode(spec: d.totp) {
                put(c.code, t("One-time code"))
            } else if !d.totp.isEmpty {
                flash(t("That one-time code setting isn’t valid."), icon: "exclamationmark.triangle.fill")
            }
        default: if !d.password.isEmpty { put(d.password, t("Password")) }
        }
    }

    /// The breach check: only five characters of each password's SHA-1 leave the device, and the list of breached sites
    /// comes whole. Throws when a lookup fails, rather than report a partial check as clean.
    func runBreachCheck() async throws {
        let gen = lockGen
        // Not locked meanwhile (the items after a lock are skipped, so the count would be short), nor turned off.
        let on = { gen == self.lockGen && UserDefaults.standard.bool(forKey: Prefs.breachCheck) }
        breachCounted = false
        var found: [String: UInt64] = [:]
        var seen: [String: UInt64] = [:]
        for s in try await call({ $0.breachItems() }) {
            guard on() else { return }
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
        guard on() else { return }
        (breached, breachCounted) = (found, true)
        // Last, so the passwords are checked without it too.
        try await call { try $0.loadBreachedSites() }
        if gen == lockGen { reload() }
    }

    /// The breach check was turned off: nothing more is said of breached passwords or sites.
    func forgetBreaches() {
        breached = [:]
        breachCounted = false
        core.forgetBreachedSites()
        if !locked { reload() }
    }
}
