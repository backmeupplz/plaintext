import StoreKit
import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

@main
struct PlaintextMain: App {
    @State private var model: AppModel
    #if os(macOS)
    @AppStorage(Prefs.keepRunning) private var keepRunning = true
    #endif
    #if os(iOS)
    @UIApplicationDelegateAdaptor private var delegate: AppDelegate
    #else
    @NSApplicationDelegateAdaptor private var delegate: MacDelegate
    #endif

    init() {
        setLanguage(code: appLanguage)
        #if os(macOS)
        // After a crash or a kill macOS would open the window again, at a login start too, which has none
        // (MacDelegate). Nothing is lost: an unlock starts afresh, and SwiftUI keeps the window's place itself.
        UserDefaults.standard.register(defaults: ["ApplePersistenceIgnoreState": true])
        LanguageSection.matchDirection()
        #if !DEBUG
        Upgrade.start() // before the model opens the vaults (a Debug build runs beside the installed app)
        #endif
        #endif
        _model = State(initialValue: AppModel())
        #if DEBUG && os(macOS)
        ShotDriver.start()
        #endif
    }

    var body: some Scene {
        WindowGroup(id: "main") {
            RootView()
                .environmentObject(model)
                .tint(Palette.accent)
                #if os(macOS)
                .frame(minWidth: 820, minHeight: 520)
                #endif
        }
        .commands { AppCommands(model: model) }
        #if os(macOS)
        Window(t("Keyboard Shortcuts"), id: "shortcuts") { ShortcutsView() }
            .windowResizability(.contentSize)
            .defaultPosition(.center)
        Settings {
            SettingsRoot()
                .environmentObject(model)
                .tint(Palette.accent)
                .frame(width: 560, height: 640)
        }
        // While Plaintext keeps running in the background (Settings → Quick Access).
        // Read only: ⌘-dragging the icon out hides it until the next launch, without turning the setting off.
        MenuBarExtra(isInserted: Binding(get: { keepRunning }, set: { _ in })) {
            MenuBarMenu().environmentObject(model)
        } label: {
            Image(systemName: model.locked ? "lock.fill" : "lock.open.fill").accessibilityLabel("Plaintext")
        }
        #endif
    }
}

struct RootView: View {
    @EnvironmentObject var model: AppModel
    /// Asked from the banner, which may go away before the person answers.
    @State private var leaving: AppModel.LeaveRequest?
    @Environment(\.scenePhase) private var phase
    @Environment(\.requestReview) private var requestReview
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #endif

    var body: some View {
        ZStack {
            Palette.bg.ignoresSafeArea()
            if model.known.isEmpty || model.onboarding {
                Onboarding()
            } else if model.locked {
                UnlockView()
            } else {
                HomeView()
            }
        }
        .overlay(alignment: .bottom) { ToastView() }
        .overlay(alignment: .top) { BannerView(leaving: $leaving) }
        #if os(macOS)
        .background(MainWindow.Mark())
        .onAppear { MainWindow.openNew = openWindow }
        #endif
        .task { Purchases.listen(model) }
        // The App Store's rating dialog, once the toast of a copy or save is gone and nothing came over the items.
        .task(id: model.rateTurn) {
            guard model.rateTurn != 0 else { return }
            try? await Task.sleep(for: .seconds(2.5))
            if !Task.isCancelled, model.mayAskToRate() { requestReview() }
        }
        #if DEBUG && os(macOS)
        .task { await ShotDriver.signIn(model) }
        #endif
        .leaveDialog($leaving)
        // An item link, opened anywhere: in this window, not a new one of the Mac's.
        .onOpenURL { model.openLink($0.absoluteString) }
        #if os(macOS)
        .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
        #endif
        // Another password manager moving its items here (Credential Exchange, iOS and macOS 26).
        // The literal is ASCredentialExchangeActivity, named here so older systems need no check.
        .onContinueUserActivity("ASCredentialExchangeActivity") { a in
            if let token = a.userInfo?["ASCredentialImportToken"] as? UUID { model.exchangeToken = token }
        }
        .sheet(isPresented: Binding(
            get: { model.exchangeToken != nil && !model.locked && !model.onboarding && !model.known.isEmpty },
            // A lock closes it too: keep the token for after the unlock.
            set: { if !$0 && !model.locked { model.exchangeToken = nil } }
        )) {
            if let token = model.exchangeToken { ExchangeImportView(exchange: token).environmentObject(model) }
        }
        .unsentDialog(Binding(reading: { model.reviewInSettings ? nil : model.reviewing }, set: { model.reviewing = $0 }))
        // A notice from an account's server (a change to its terms, say), once: said to be from the server.
        // A sheet, not an alert: a long one scrolls on the Mac too.
        .sheet(isPresented: Binding(reading: { model.notice != nil && !model.locked && !model.onboarding }, set: { _ in })) {
            if let n = model.notice { NoticeSheet(account: n.account, notice: n.notice).environmentObject(model) }
        }
        .confirmationDialog(
            model.purging.map { t("Delete {title} for good?", ["title": $0.title.isEmpty ? t("Untitled") : $0.title]) } ?? t("Delete this item for good?"),
            isPresented: Binding(reading: { model.purging != nil }, set: { if !$0 { model.purging = nil } }),
            titleVisibility: .visible,
            presenting: model.purging
        ) { s in
            Button("Delete for good", role: .destructive) { model.deleteForGood(s.ref) }
        } message: { _ in
            Text("It's gone from every device, with its attachments and history. This can't be undone.")
        }
        .onChanged(of: model.inboxCount) { _, _ in model.updateBadge() }
        .onChanged(of: model.known.isEmpty) { _, none in if none { AppBadge.show(0) } }
        .onReceive(Timer.publish(every: 60, on: .main, in: .common).autoconnect()) { _ in
            if phase == .active { Task { await model.syncAll() } }
        }
    }
}

/// A server's notice (`AppModel.notice`), as plain text; either button dismisses it on every device.
struct NoticeSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openURL) private var openURL
    let account: AccountInfo
    let notice: NoticeInfo

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(t("A notice from {server}", ["server": account.server.components(separatedBy: "://").last ?? account.server])).font(.headline)
            ScrollView {
                Text(verbatim: notice.text).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
            }
            HStack {
                Spacer()
                if let url = notice.url.flatMap(URL.init(string:)), let host = url.host() {
                    Button(t("Read more on {host}", ["host": host])) {
                        model.dismissNotice(account: account.id, id: notice.id)
                        openURL(url)
                    }
                }
                // No keyboard shortcut: it pops up after a sync, and a Return meant for something else mustn't dismiss it unread.
                Button("OK") { model.dismissNotice(account: account.id, id: notice.id) }
                    .buttonStyle(.borderedProminent)
            }
        }
        .padding(24)
        #if os(macOS)
        .frame(width: 480, height: 420)
        #else
        .presentationDetents([.medium, .large])
        #endif
        .interactiveDismissDisabled()
    }
}

#if os(macOS)
/// The Mac Settings window: nothing in it works while the app is locked, and
/// locking tears down its navigation and sheets (Add a device, an agent key).
struct SettingsRoot: View {
    @EnvironmentObject var model: AppModel
    @State private var leaving: AppModel.LeaveRequest?

    var body: some View {
        if model.locked {
            ContentUnavailableView {
                Label("Plaintext is locked", systemImage: "lock.fill")
            } description: {
                Text(model.known.isEmpty || model.onboarding ? t("Finish setting up Plaintext in its main window first.") : t("Unlock it in the main window to change settings."))
            }
            .background(Palette.bg)
        } else {
            NavigationStack { SettingsView() }
                .environment(\.settingsWindow, true)
                // The main window's banner is out of sight behind this window.
                .overlay(alignment: .top) { BannerView(leaving: $leaving, inSettings: true) }
                .leaveDialog($leaving)
                .unsentDialog(Binding(reading: { model.reviewInSettings ? model.reviewing : nil }, set: { model.reviewing = $0 }))
        }
    }
}
#endif

/// Locking, the privacy cover and clearing the clipboard, for the app's whole
/// life: a Mac app keeps running with its window closed.
@MainActor
enum Guard {
    private static var started = false
    private static var autoLock: Int { UserDefaults.standard.integer(forKey: Prefs.autoLockMinutes) }
    /// No touch, typing or click for this long locks. "Immediately" locks on
    /// leaving the app, and after a minute without use while in it. "When this device locks" has no such time on a Mac,
    /// which says when it locks; iOS may not (`slept`), so there 8 hours, the longest choice, locks all the same.
    static var idleLimit: TimeInterval {
        #if os(macOS)
        if autoLock == Prefs.onDeviceLock { return .infinity }
        #endif
        return Double((autoLock == Prefs.onDeviceLock ? 480 : max(autoLock, 1)) * 60)
    }

    #if os(iOS)
    /// How long this device has been asleep since it started: it sleeps only with its screen off. A suspended app isn't
    /// told that the device locked (`protectedDataWillBecomeUnavailable`), so on its return this tells.
    /// (In Double: read one after the other, the second clock can be ahead on a device that never slept.)
    private static var slept: TimeInterval { (Double(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)) - Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW))) / 1e9 }
    private static var sleptAtLeaving = slept
    #endif

    /// Runs `f` after any change to the defaults, in a turn of its own: the change is posted right where it's made, which
    /// can be inside UIKit's own once-only setup while it lays out a text field. Laying anything out there needs that
    /// same setup again, which crashed the app as it launched or opened a link (#1940).
    @discardableResult
    static func onDefaultsChange(_ f: @escaping @MainActor () -> Void) -> NSObjectProtocol {
        NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil, queue: .main) { _ in
            DispatchQueue.main.async { f() }
        }
    }

    static func start(_ model: AppModel) {
        guard !started else { return }
        started = true
        func on(_ name: Notification.Name, _ f: @escaping @MainActor (Notification) -> Void) {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { n in MainActor.assumeIsolated { f(n) } }
        }
        Activity.onIdle = { [weak model] in
            // A lock-screen sign-in the owner's check allowed expires like an unlock.
            guard let model, !model.locked || model.ownerCheckActive else { return false }
            model.lock()
            return true
        }
        Activity.watch()
        RunLoop.main.add(Timer(timeInterval: 15, repeats: true) { _ in MainActor.assumeIsolated { _ = Activity.check() } }, forMode: .common)
        // Agents' sessions waiting for you (UI.md "Inbox"): also with the Mac's window closed, while unlocked.
        RunLoop.main.add(Timer(timeInterval: 30, repeats: true) { _ in MainActor.assumeIsolated { model.pollApprovals() } }, forMode: .common)
        Approvals.start(model)
        #if os(iOS)
        // Not while the browser shows the approval page for a security key (`external`, once).
        on(UIApplication.didEnterBackgroundNotification) { _ in
            sleptAtLeaving = slept
            if autoLock == 0 && !model.external { model.lock() }
        }
        // Time away counts as time without use.
        on(UIApplication.willEnterForegroundNotification) { _ in
            model.external = false
            if autoLock == Prefs.onDeviceLock && slept - sleptAtLeaving > 1 { model.lock() }
            Activity.check()
            model.refreshAutoFill(again: true)
            // What AutoFill saved meanwhile (a new passkey, say).
            Task { await model.syncAll() }
        }
        on(UIApplication.protectedDataWillBecomeUnavailableNotification) { _ in model.lock() }
        // The app switcher snapshot shows nothing, onboarding (the Secret Key) included.
        on(UIScene.willDeactivateNotification) { n in
            PrivacyCover.set(n.object as? UIWindowScene, true)
            model.rateTurn = 0 // the rating dialog never greets a return
        }
        on(UIScene.didActivateNotification) { n in
            PrivacyCover.set(n.object as? UIWindowScene, PrivacyCover.capturedHidden)
            TouchWatcher.install() // a new iPad window too
        }
        on(UIScreen.capturedDidChangeNotification) { _ in PrivacyCover.refresh() }
        onDefaultsChange { PrivacyCover.refresh() }
        #if DEBUG
        // UI tests fold an iPhone Duo by turning it (-foldOnTurn, AutoFillTests.testFoldKeepsThePlace): sideways the
        // window's size classes are the inner display's (regular both ways), upright the cover's. The simulator has no
        // fold from the command line.
        if #available(iOS 17, *), ProcessInfo.processInfo.arguments.contains("-foldOnTurn") {
            UIDevice.current.beginGeneratingDeviceOrientationNotifications()
            on(UIDevice.orientationDidChangeNotification) { _ in
                let open = UIDevice.current.orientation.isLandscape
                guard open || UIDevice.current.orientation == .portrait else { return }
                for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                    for w in scene.windows {
                        guard let vc = w.rootViewController else { continue }
                        if open {
                            vc.traitOverrides.horizontalSizeClass = .regular
                            vc.traitOverrides.verticalSizeClass = .regular
                        } else {
                            vc.traitOverrides.remove(UITraitHorizontalSizeClass.self)
                            vc.traitOverrides.remove(UITraitVerticalSizeClass.self)
                        }
                    }
                }
            }
        }
        #endif
        #else
        DistributedNotificationCenter.default().addObserver(forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { model.lock() }
        }
        // Sleep and switching to another user lock too, as on Windows and Linux.
        for name in [NSWorkspace.willSleepNotification, NSWorkspace.sessionDidResignActiveNotification] {
            NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main) { _ in MainActor.assumeIsolated { model.lock() } }
        }
        on(NSApplication.didResignActiveNotification) { _ in
            model.rateTurn = 0
            if model.leavingLocks { model.lock(keepClipboard: MainWindow.leavingToPaste) }
            MainWindow.leavingToPaste = false
        }
        on(NSApplication.didBecomeActiveNotification) { _ in
            if !Bridge.shared.asking && !model.confirming { model.external = false } // a question brings the app up, then the system's prompt
            MainWindow.leavingToPaste = false
            Activity.check()
            model.refreshAutoFill(again: true)
            // What AutoFill or a browser saved meanwhile (a new passkey, say).
            Task { await model.syncAll() }
        }
        on(NSApplication.willTerminateNotification) { _ in Clipboard.clear() }
        // Sheets and Settings are windows of their own: hide each one as it appears.
        on(NSWindow.didBecomeKeyNotification) { _ in NoCapture.apply() }
        onDefaultsChange { NoCapture.apply() }
        #endif
    }
}

struct ToastView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if let toast = model.toast {
            HStack(spacing: 10) {
                Image(systemName: toast.icon).foregroundStyle(Palette.accent).bounces(toast.id)
                Text(toast.text).font(.subheadline.weight(.medium)).lineLimit(2)
                if let undo = toast.undo {
                    Button("Undo") {
                        undo()
                        model.toast = nil
                    }
                    .font(.subheadline.weight(.semibold))
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .background(.regularMaterial, in: Capsule())
            .overlay(Capsule().stroke(Palette.line))
            .padding(.bottom, 24)
            .transition(.move(edge: .bottom).combined(with: .opacity))
            .task(id: toast.id) {
                announce(toast.undo == nil ? toast.text : t("{text}. Undo is available.", ["text": toast.text]))
                try? await Task.sleep(for: .seconds(toast.undo == nil && !toast.long ? 2 : Device.undoSeconds))
                withAnimation(.easeIn(duration: 0.2)) { if model.toast?.id == toast.id { model.toast = nil } }
            }
            .accessibilityAddTraits(.updatesFrequently)
        }
    }
}

extension View {
    /// Confirm leaving a vault, warning as the CLI does.
    func leaveDialog(_ request: Binding<AppModel.LeaveRequest?>) -> some View {
        modifier(LeaveDialog(request: request))
    }

    /// Show what dropping a vault's unsent changes would lose, then drop them.
    func unsentDialog(_ request: Binding<AppModel.UnsentRequest?>) -> some View {
        modifier(UnsentDialog(request: request))
    }
}

private struct LeaveDialog: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var request: AppModel.LeaveRequest?

    func body(content: Content) -> some View {
        content.confirmationDialog(
            request.map(title) ?? "",
            isPresented: Binding(get: { request != nil }, set: { if !$0 { request = nil } }),
            titleVisibility: .visible,
            presenting: request
        ) { r in
            Button(r.deletes ? t("Delete vault") : t("Leave vault"), role: .destructive) { Task { await model.leave(r) } }
        } message: { r in
            Text(warning(r))
        }
    }

    private func title(_ r: AppModel.LeaveRequest) -> String {
        guard let name = r.check.name.map(vaultName) else { return r.deletes ? t("Delete this vault?") : t("Leave this vault?") }
        return r.deletes ? t("Delete {name}?", ["name": name]) : t("Leave {name}?", ["name": name])
    }

    private func warning(_ r: AppModel.LeaveRequest) -> String {
        let c = r.check
        // A vault this device can't open has no name here: say which one by its id.
        var s = c.name == nil ? t("Vault {id}.", ["id": r.vault]) + " " : ""
        if r.deletes {
            s += t("Nobody else can use this vault now, so it will be deleted for good, with everything in it.")
        } else if let others = c.others {
            s += t("This takes you and your agents out of the vault. Everyone else in it keeps access: {names}.", ["names": others.joined(separator: ", ")])
        } else {
            s += t("This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it.")
        }
        if c.ownLogin { s += " " + t("It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.") }
        if c.onlyOwner { s += " " + t("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.") }
        if c.mayDelete { s += " " + t("It counts against your storage: if none of the others has room for it, it's deleted for everyone.") }
        if c.unsent && !r.deletes { s += " " + t("Changes to it that haven't reached the server yet are lost.") }
        return s
    }
}

private struct UnsentDialog: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var request: AppModel.UnsentRequest?

    func body(content: Content) -> some View {
        content.confirmationDialog(
            (request?.changes.name).map { t("Drop changes to {name}?", ["name": vaultName($0)]) } ?? t("Drop changes to this vault?"),
            isPresented: Binding(get: { request != nil }, set: { if !$0 { request = nil } }),
            titleVisibility: .visible,
            presenting: request
        ) { r in
            Button("Drop changes", role: .destructive) { Task { await model.discard(r) } }
        } message: { r in
            Text(summary(r.changes))
        }
    }

    private func summary(_ c: UnsentChanges) -> String {
        // Ends with a colon when the lines below list the changes.
        let listed = !c.changed.isEmpty || c.deleted > 0 || c.renamed
        let name = ["name": vaultName(c.name)]
        var lines = [c.unlisted
            ? (listed ? t("{name} isn't shared with you any more, so these changes on this device can't be sent:", name) : t("{name} isn't shared with you any more, so these changes on this device can't be sent.", name))
            : (listed ? t("You can only read {name} now, so these changes on this device can't be sent:", name) : t("You can only read {name} now, so these changes on this device can't be sent.", name))]
        if !c.changed.isEmpty {
            let items = c.changed.prefix(8).joined(separator: ", ")
            lines.append(c.changed.count > 8 ? t("Added or edited: {items} and {n} more", n: c.changed.count - 8, ["items": items]) : t("Added or edited: {items}", ["items": items]))
        }
        if c.deleted > 0 { lines.append(t("{n} items deleted", n: Int(c.deleted))) }
        if c.renamed { lines.append(t("The vault's name, description or templates changed")) }
        lines.append(c.unlisted
            ? t("This device has the only copy of these changes, so they can't be recovered once dropped.")
            : t("Dropping them downloads the vault again from the server. Copy out anything you want to keep first."))
        return lines.joined(separator: "\n")
    }
}

struct BannerView: View {
    @EnvironmentObject var model: AppModel
    @Binding var leaving: AppModel.LeaveRequest?
    /// In the Mac Settings window, whose own dialog then asks.
    var inSettings = false

    var body: some View {
        if let text = model.banner {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "exclamationmark.circle.fill").foregroundStyle(Palette.warn)
                Text(text).font(.subheadline).foregroundStyle(Palette.fg).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if let l = model.bannerLeave, l.text == text {
                    Button("Leave…") { Task { leaving = await model.leaveRequest(account: l.account, vault: l.vault) } }
                        .font(.subheadline.weight(.semibold))
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                }
                if let u = model.bannerUnsent, u.text == text {
                    Button("Review…") {
                        Task {
                            let r = await model.unsentRequest(account: u.account, vault: u.vault)
                            model.reviewInSettings = inSettings
                            model.reviewing = r
                        }
                    }
                        .font(.subheadline.weight(.semibold))
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                }
                Button { model.banner = nil } label: { Image(systemName: "xmark").foregroundStyle(Palette.muted) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Dismiss")
            }
            .padding(14)
            .background(Palette.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Palette.line))
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .frame(maxWidth: 560)
            .transition(.move(edge: .top).combined(with: .opacity))
            .task(id: text) {
                announce(text)
                // One with an action stays until it's used or dismissed.
                if model.bannerUnsent?.text == text { return }
                try? await Task.sleep(for: .seconds(Device.voiceOver ? 20 : 8))
                withAnimation { if model.banner == text { model.banner = nil } }
            }
        }
    }
}

struct AppCommands: Commands {
    var model: AppModel
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #endif

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("New Item") { model.newItem() }
                .keyboardShortcut("n")
                .disabled(model.locked)
            #if os(macOS)
            // Sync runs by itself; this asks now, and says so over the list (UI.md "Keyboard-first").
            Button("Sync Now") { Task { await model.syncAll(quiet: false) } }
                .keyboardShortcut("r")
                .disabled(model.locked)
            #endif
        }
        #if os(macOS)
        CommandGroup(replacing: .appTermination) {
            Button("Quit Plaintext") { MacDelegate.quit() }.keyboardShortcut("q")
        }
        // ⌘C copies the selected item's password unless text is being edited.
        CommandGroup(replacing: .pasteboard) {
            Button("Cut") { NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: nil) }.keyboardShortcut("x")
            Button("Copy") {
                if NSApp.keyWindow?.firstResponder is NSText || model.editor != nil {
                    NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
                } else if model.summary(model.selection) != nil {
                    model.copyShown("password")
                } else {
                    NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
                }
            }
            .keyboardShortcut("c")
            Button("Paste") { NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil) }.keyboardShortcut("v")
            Button("Select All") {
                // In the item search, ⌘A picks the items the list shows (after a search, the matches), as the list's own
                // does; any other field selects its text (UI.md "Selecting many").
                // (One match or none: the search's text, to type it again.)
                if model.searching, model.editor == nil, model.tagAsk == nil, model.listsShown > 0, model.navIsList, model.items.count > 1 {
                    model.selectAll(touch: false)
                } else if model.listFocused, model.editor == nil, model.tagAsk == nil, model.navIsList {
                    // The list itself, as its List did.
                    model.listSelection.wrappedValue = Set(model.items.map(\.key))
                } else {
                    NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil)
                }
            }
            .keyboardShortcut("a")
        }
        #endif
        CommandGroup(after: .help) {
            Button("Send Feedback…") { Feedback.send(model) }
            #if os(macOS)
            // ⌘? is the system's Help search.
            Button("Keyboard Shortcuts") { openWindow(id: "shortcuts") }
                .keyboardShortcut("/")
            #endif
        }
        CommandMenu("Item") {
            Button("Find") { model.focusSearch = true }
                .keyboardShortcut("f")
                .disabled(model.locked)
            Divider()
            #if os(iOS)
            // An iPad's keyboard: every item the list shows, as *Select*'s *Select All* (the Mac's list takes ⌘A itself).
            Button(t("Select All")) { model.selectAll(touch: true) }
                .keyboardShortcut("a")
                .disabled(model.locked || model.editor != nil || model.tagAsk != nil || model.searching || model.listsShown == 0 || !model.navIsList || model.items.isEmpty)
            Button("Copy Password") { model.copyShown("password") }
                .keyboardShortcut("c")
                .disabled(model.selection == nil || model.editor != nil || model.searching)
            #endif
            Button("Copy Username") { model.copyShown("username") }
                .keyboardShortcut("c", modifiers: [.command, .shift])
                .disabled(model.selection == nil)
            Button("Copy One-Time Code") { model.copyShown("totp") }
                .keyboardShortcut("c", modifiers: [.command, .option])
                .disabled(model.summary(model.selection)?.hasTotp != true)
            Divider()
            Button("Edit") { model.summary(model.selection).map { model.edit($0.ref) } }
                .keyboardShortcut("e")
                .disabled(model.summary(model.selection).map { !model.canEdit($0.ref) || $0.trashed > 0 } ?? true)
            Divider()
            Button("Lock") { model.lock() }
                .keyboardShortcut("l", modifiers: [.command, .control])
                .disabled(model.locked)
        }
    }
}
