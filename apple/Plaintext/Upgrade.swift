#if os(macOS)
import AppKit

/// A newer Plaintext opened while an older one runs, usually in the menu bar (DESIGN.md "Opening a newer version"). The
/// new process asks, tells the older one to quit, and then starts as usual. Opened from another folder (a disk image,
/// say), macOS starts it beside the older one. Where it replaced the older one's file, macOS only brings that one forward,
/// which then starts the version now in its place (`openNewer`).
///
/// The sandbox lets neither quit the other (`terminate()` is refused), nor read an app elsewhere on the disk. So a
/// running app keeps its version in their settings, and quits when a distributed notification asks it to. Any program of
/// this user can post that, and it does no more than ⌘Q would.
@MainActor
enum Upgrade {
    /// This process's own: its file may hold a later one by now.
    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
    private static let runningKey = "runningVersions"
    private static let quit = Notification.Name("com.borodutch.plaintext.quit")

    nonisolated static func newer(_ a: String, than b: String) -> Bool { a.compare(b, options: .numeric) == .orderedDescending }

    enum Move { case ask, forward, ignore }
    /// What to do about another running copy of version `its` (nil for 0.1.17 and earlier, which don't tell theirs): the
    /// older one is asked about, and otherwise it's the one that stays. Of two of one version, the one that started
    /// `earlier` does, or both would go.
    nonisolated static func move(mine: String, its: String?, earlier: Bool) -> Move {
        guard let its, !newer(mine, than: its) else { return .ask }
        return earlier || newer(its, than: mine) ? .forward : .ignore
    }

    /// At launch, before anything opens the vaults: offers to restart an older version that runs into this one, and
    /// returns once it has quit. *Not now*, or the same or a later version running: that one comes forward instead.
    static func start() {
        let me = NSRunningApplication.current
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: Bundle.main.bundleIdentifier ?? "").filter { $0 != me }
        // Each running copy's version, by its process id, which each leaves as it starts.
        let versions = (UserDefaults.standard.dictionary(forKey: runningKey) as? [String: String] ?? [:])
            .filter { v in running.contains { "\($0.processIdentifier)" == v.key } }
        UserDefaults.standard.set(versions.merging(["\(getpid())": version]) { $1 }, forKey: runningKey)
        let moves = running.map { app in
            let earlier = (app.launchDate ?? .distantPast, app.processIdentifier) < (me.launchDate ?? Date(), me.processIdentifier)
            return (app: app, its: versions["\(app.processIdentifier)"], move: move(mine: version, its: versions["\(app.processIdentifier)"], earlier: earlier))
        }
        if let stays = moves.first(where: { $0.move == .forward }) {
            forward(stays.app)
            exit(0)
        }
        let older = moves.filter { $0.move == .ask }
        for o in older where !ask(o.app, canRestart: o.its != nil) {
            forward(o.app)
            exit(0)
        }
        if !older.isEmpty { openWindow() }
        DistributedNotificationCenter.default().addObserver(forName: quit, object: "\(getpid())", queue: .main) { _ in
            // An open sheet, such as the editor, keeps it from quitting.
            MainActor.assumeIsolated { MacDelegate.quit() }
        }
    }

    /// Whether `old` has quit, so this one can start; false for *Not now*.
    private static func ask(_ old: NSRunningApplication, canRestart: Bool) -> Bool {
        _ = NSApplication.shared // SwiftUI hasn't made it yet
        NSApp.activate()
        var body = canRestart
            ? t("An older version is still running. Restarting locks it and opens version {version}.", ["version": version])
            : t("An older version is still running. Quit it from its menu bar icon or with ⌘Q in its window, and version {version} opens by itself.", ["version": version])
        while !old.isTerminated {
            let a = NSAlert()
            a.messageText = canRestart ? t("Restart Plaintext to update?") : t("Quit the older version to update")
            a.informativeText = body
            if canRestart { a.addButton(withTitle: t("Restart")) }
            let later = a.addButton(withTitle: t("Not now"))
            if canRestart { later.keyEquivalent = "\u{1b}" }
            (a.window as? NSPanel)?.hidesOnDeactivate = false // over the older one, once that's in front
            // It quit meanwhile, from its menu bar icon say: nothing left to ask.
            let watch = Timer(timeInterval: 0.2, repeats: true) { _ in MainActor.assumeIsolated { if old.isTerminated { NSApp.stopModal() } } }
            RunLoop.main.add(watch, forMode: .common)
            let answer = a.runModal()
            watch.invalidate()
            a.window.orderOut(nil)
            if old.isTerminated { break }
            guard canRestart, answer == .alertFirstButtonReturn else { return false }
            DistributedNotificationCenter.default().postNotificationName(quit, object: "\(old.processIdentifier)", userInfo: nil, deliverImmediately: true)
            wait(3) { old.isTerminated }
            if old.isTerminated { break }
            // Still there: a sheet is open, or it asks about an import, or waits for a Save. It comes forward, under the
            // question.
            NSApp.yieldActivation(to: old)
            old.activate(from: .current)
            body = t("The older version is still open. Save or close what you have open there, then restart.")
        }
        return true
    }

    /// The question's run loop took the event macOS starts an app with, without which SwiftUI opens no window: sent again
    /// once SwiftUI is there for it. Then to the front, as the older version may have been in front when it quit, and macOS
    /// gave that to another app (which `activate()` alone doesn't take back).
    private static func openWindow() {
        NotificationCenter.default.addObserver(forName: NSApplication.didFinishLaunchingNotification, object: nil, queue: .main) { _ in
            let start = NSAppleEventDescriptor(eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAEOpenApplication), targetDescriptor: .currentProcess(), returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
            _ = try? start.sendEvent(options: .noReply, timeout: 1)
            DispatchQueue.main.async { MainActor.assumeIsolated { openSelf() } }
        }
    }

    private static var openedSelf = Date.distantPast

    /// To the front, with a window when none is open. Not someone opening the app, so `openNewer` stays out of it: a
    /// browser or `ssh` may be waiting for an answer.
    static func openSelf() {
        openedSelf = Date()
        NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: NSWorkspace.OpenConfiguration())
    }

    private static func forward(_ app: NSRunningApplication) {
        _ = NSApplication.shared
        NSApp.yieldActivation(to: app)
        // Opened again, it also shows the window it had closed. In this one's place it was, just now (`openNewer`).
        if let url = app.bundleURL, url.standardizedFileURL.path != Bundle.main.bundleURL.standardizedFileURL.path {
            var done = false
            NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, _ in DispatchQueue.main.async { done = true } }
            wait(3) { done }
        }
        app.activate(from: .current)
    }

    /// Up to `seconds`, with the run loop going, which `isTerminated` and the workspace's answers need.
    private static func wait(_ seconds: TimeInterval, until done: () -> Bool) {
        let end = Date(timeIntervalSinceNow: seconds)
        while !done(), end.timeIntervalSinceNow > 0 { RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05)) }
    }

    /// The version `openNewer` last started and when: a click on the Dock icon opens the app too, and shouldn't ask each time.
    private static var offered: (version: String, at: Date)?

    /// The running app was opened again: starts the newer version that replaced its file, if one did, which asks.
    static func openNewer() {
        guard openedSelf.timeIntervalSinceNow < -5 else { return }
        let url = Bundle.main.bundleURL
        guard let there = NSDictionary(contentsOf: url.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String, newer(there, than: version) else { return }
        if let offered, offered.version == there, offered.at.timeIntervalSinceNow > -24 * 3600 { return }
        offered = (there, Date())
        let new = NSWorkspace.OpenConfiguration()
        new.createsNewApplicationInstance = true
        NSWorkspace.shared.openApplication(at: url, configuration: new) { app, _ in
            // Handed over: macOS keeps an app in front while its password field has the keyboard.
            DispatchQueue.main.async {
                guard let app else { return offered = nil } // not all of it there yet, or macOS refused it
                NSApp.yieldActivation(to: app)
                app.activate(from: .current)
            }
        }
    }
}
#endif
