import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

@main
struct PlaintextMain: App {
    @StateObject private var model = AppModel()
    #if os(iOS)
    @UIApplicationDelegateAdaptor private var delegate: AppDelegate
    #endif

    init() {
        #if DEBUG && os(macOS)
        ShotDriver.start()
        #endif
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(model)
                .tint(Palette.accent)
                #if os(macOS)
                .frame(minWidth: 820, minHeight: 520)
                #endif
        }
        .commands { AppCommands(model: model) }
        #if os(macOS)
        Settings {
            SettingsRoot()
                .environmentObject(model)
                .tint(Palette.accent)
                .frame(width: 560, height: 640)
        }
        #endif
    }
}

struct RootView: View {
    @EnvironmentObject var model: AppModel
    /// Asked from the banner, which may go away before the person answers.
    @State private var leaving: AppModel.LeaveRequest?
    @Environment(\.scenePhase) private var phase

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
        .task { Purchases.listen(model) }
        #if DEBUG && os(macOS)
        .task { await ShotDriver.signIn(model) }
        #endif
        .leaveDialog($leaving)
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
            if let token = model.exchangeToken { ImportView(exchange: token).environmentObject(model) }
        }
        .unsentDialog(Binding(get: { model.reviewInSettings ? nil : model.reviewing }, set: { model.reviewing = $0 }))
        // A notice from an account's server (a change to its terms, say), once: said to be from the server.
        // A sheet, not an alert: a long one scrolls on the Mac too.
        .sheet(isPresented: Binding(get: { model.notice != nil && !model.locked && !model.onboarding }, set: { _ in })) {
            if let n = model.notice { NoticeSheet(account: n.account, notice: n.notice).environmentObject(model) }
        }
        .confirmationDialog(
            "Delete \(model.purging.map { $0.title.isEmpty ? "Untitled" : $0.title } ?? "this item") for good?",
            isPresented: Binding(get: { model.purging != nil }, set: { if !$0 { model.purging = nil } }),
            titleVisibility: .visible,
            presenting: model.purging
        ) { s in
            Button("Delete for good", role: .destructive) { model.deleteForGood(s.ref) }
        } message: { _ in
            Text("It's gone from every device, with its attachments and history. This can't be undone.")
        }
        .onChange(of: model.inboxCount) { _, _ in model.updateBadge() }
        .onChange(of: model.known.isEmpty) { _, none in if none { AppBadge.show(0) } }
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
            Text("A notice from \(account.server.components(separatedBy: "://").last ?? account.server)").font(.headline)
            ScrollView {
                Text(verbatim: notice.text).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
            }
            HStack {
                Spacer()
                if let url = notice.url.flatMap(URL.init(string:)), let host = url.host() {
                    Button("Read more on \(host)") {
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
                Text(model.known.isEmpty || model.onboarding ? "Finish setting up Plaintext in its main window first." : "Unlock it in the main window to change settings.")
            }
            .background(Palette.bg)
        } else {
            NavigationStack { SettingsView() }
                // The main window's banner is out of sight behind this window.
                .overlay(alignment: .top) { BannerView(leaving: $leaving, inSettings: true) }
                .leaveDialog($leaving)
                .unsentDialog(Binding(get: { model.reviewInSettings ? model.reviewing : nil }, set: { model.reviewing = $0 }))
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
    /// leaving the app, and after a minute without use while in it.
    static var idleLimit: TimeInterval { Double(max(autoLock, 1) * 60) }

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
        #if os(iOS)
        // Not while the browser shows the approval page for a security key (`external`, once).
        on(UIApplication.didEnterBackgroundNotification) { _ in if autoLock == 0 && !model.external { model.lock() } }
        // Time away counts as time without use.
        on(UIApplication.willEnterForegroundNotification) { _ in model.external = false; Activity.check(); model.refreshAutoFill(again: true) }
        on(UIApplication.protectedDataWillBecomeUnavailableNotification) { _ in model.lock() }
        // The app switcher snapshot shows nothing, onboarding (the Secret Key) included.
        on(UIScene.willDeactivateNotification) { n in PrivacyCover.set(n.object as? UIWindowScene, true) }
        on(UIScene.didActivateNotification) { n in
            PrivacyCover.set(n.object as? UIWindowScene, PrivacyCover.capturedHidden)
            TouchWatcher.install() // a new iPad window too
        }
        on(UIScreen.capturedDidChangeNotification) { _ in PrivacyCover.refresh() }
        on(UserDefaults.didChangeNotification) { _ in PrivacyCover.refresh() }
        #if DEBUG
        // UI tests fold an iPhone Duo by turning it (-foldOnTurn, AutoFillTests.testFoldKeepsThePlace): sideways the
        // window's size classes are the inner display's (regular both ways), upright the cover's. The simulator has no
        // fold from the command line.
        if ProcessInfo.processInfo.arguments.contains("-foldOnTurn") {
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
        on(NSApplication.didResignActiveNotification) { _ in if autoLock == 0 && !model.external { model.lock() } }
        on(NSApplication.didBecomeActiveNotification) { _ in model.external = false; Activity.check(); model.refreshAutoFill(again: true) }
        on(NSApplication.willTerminateNotification) { _ in Clipboard.clear() }
        // Sheets and Settings are windows of their own: hide each one as it appears.
        on(NSWindow.didBecomeKeyNotification) { _ in NoCapture.apply() }
        on(UserDefaults.didChangeNotification) { _ in NoCapture.apply() }
        #endif
    }
}

struct ToastView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if let t = model.toast {
            HStack(spacing: 10) {
                Image(systemName: t.icon).foregroundStyle(Palette.accent).symbolEffect(.bounce, value: t.id)
                Text(t.text).font(.subheadline.weight(.medium)).lineLimit(2)
                if let undo = t.undo {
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
            .task(id: t.id) {
                AccessibilityNotification.Announcement(t.undo == nil ? t.text : "\(t.text). Undo is available.").post()
                try? await Task.sleep(for: .seconds(t.undo == nil && !t.long ? 2 : Device.undoSeconds))
                withAnimation(.easeIn(duration: 0.2)) { if model.toast?.id == t.id { model.toast = nil } }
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
            "Leave \(request?.check.name ?? "this vault")?",
            isPresented: Binding(get: { request != nil }, set: { if !$0 { request = nil } }),
            titleVisibility: .visible,
            presenting: request
        ) { r in
            Button("Leave vault", role: .destructive) { Task { await model.leave(r) } }
        } message: { r in
            Text(warning(r))
        }
    }

    private func warning(_ r: AppModel.LeaveRequest) -> String {
        let c = r.check
        // A vault this device can't open has no name here: say which one by its id.
        var s = c.name == nil ? "Vault \(r.vault). " : ""
        s += "This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it."
        if c.onlyOwner { s += " You're its only owner: the others keep it, but nobody can add people to it or replace its key any more." }
        if c.mayDelete { s += " It counts against your storage: if none of the others has room for it, it's deleted for everyone." }
        if c.unsent { s += " Changes to it that haven't reached the server yet are lost." }
        return s
    }
}

private struct UnsentDialog: ViewModifier {
    @EnvironmentObject var model: AppModel
    @Binding var request: AppModel.UnsentRequest?

    func body(content: Content) -> some View {
        content.confirmationDialog(
            "Drop changes to \(request?.changes.name ?? "this vault")?",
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
        let why = c.unlisted ? "\(c.name) isn't shared with you any more" : "You can only read \(c.name) now"
        var lines = ["\(why), so these changes on this device can't be sent:"]
        if !c.changed.isEmpty {
            let more = c.changed.count > 8 ? " and \(c.changed.count - 8) more" : ""
            lines.append("Added or edited: \(c.changed.prefix(8).joined(separator: ", "))\(more)")
        }
        if c.deleted > 0 { lines.append(c.deleted == 1 ? "1 item deleted" : "\(c.deleted) items deleted") }
        if c.renamed { lines.append("The vault's name or description changed") }
        if lines.count == 1 { lines[0] = String(lines[0].dropLast()) + "." }
        lines.append(c.unlisted
            ? "This device has the only copy of these changes, so they can't be recovered once dropped."
            : "Dropping them downloads the vault again from the server. Copy out anything you want to keep first.")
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
                AccessibilityNotification.Announcement(text).post()
                // One with an action stays until it's used or dismissed.
                if model.bannerUnsent?.text == text { return }
                try? await Task.sleep(for: .seconds(Device.voiceOver ? 20 : 8))
                withAnimation { if model.banner == text { model.banner = nil } }
            }
        }
    }
}

struct AppCommands: Commands {
    @ObservedObject var model: AppModel

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("New Item") { model.newItem() }
                .keyboardShortcut("n")
                .disabled(model.locked)
        }
        #if os(macOS)
        // ⌘C copies the selected item's password unless text is being edited.
        CommandGroup(replacing: .pasteboard) {
            Button("Cut") { NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: nil) }.keyboardShortcut("x")
            Button("Copy") {
                if NSApp.keyWindow?.firstResponder is NSText || model.editor != nil {
                    NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
                } else if let s = model.summary(model.selection) {
                    model.copyField(s.ref, "password")
                } else {
                    NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
                }
            }
            .keyboardShortcut("c")
            Button("Paste") { NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil) }.keyboardShortcut("v")
            Button("Select All") { NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil) }.keyboardShortcut("a")
        }
        #endif
        CommandGroup(after: .help) {
            Button("Send Feedback…") { Feedback.send(model) }
        }
        CommandMenu("Item") {
            Button("Find") { model.focusSearch = true }
                .keyboardShortcut("f")
                .disabled(model.locked)
            Divider()
            #if os(iOS)
            Button("Copy Password") { model.summary(model.selection).map { model.copyField($0.ref, "password") } }
                .keyboardShortcut("c")
                .disabled(model.selection == nil || model.editor != nil || model.searching)
            #endif
            Button("Copy Username") { model.summary(model.selection).map { model.copyField($0.ref, "username") } }
                .keyboardShortcut("c", modifiers: [.command, .shift])
                .disabled(model.selection == nil)
            Button("Copy One-Time Code") { model.summary(model.selection).map { model.copyField($0.ref, "totp") } }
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
