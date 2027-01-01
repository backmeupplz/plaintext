import SwiftUI
import UserNotifications
#if os(iOS)
import UIKit
#else
import AppKit
#endif

extension View {
    /// Usernames, codes and addresses: no capitals or autocorrect.
    func plainInput() -> some View {
        #if os(iOS)
        return self.textInputAutocapitalization(.never).autocorrectionDisabled()
        #else
        return self.autocorrectionDisabled()
        #endif
    }

    func inlineTitle() -> some View {
        #if os(iOS)
        return self.navigationBarTitleDisplayMode(.inline)
        #else
        return self
        #endif
    }

    func urlKeyboard() -> some View {
        #if os(iOS)
        return self.keyboardType(.URL)
        #else
        return self
        #endif
    }
}

enum Haptics {
    static func tap() {
        #if os(iOS)
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        #endif
    }
}

extension EnvironmentValues {
    /// HomeView's layout: sidebar and columns (true) or the phone's tabs and stacks, from the window's size classes.
    @Entry var split = true
    /// The Mac's Settings window: what's shown in the main one closes nothing there.
    @Entry var settingsWindow = false
}

enum Device {
    static var name: String {
        #if os(iOS)
        return UIDevice.current.name
        #else
        return Host.current().localizedName ?? "Mac"
        #endif
    }

    static var voiceOver: Bool {
        #if os(iOS)
        return UIAccessibility.isVoiceOverRunning
        #else
        return NSWorkspace.shared.isVoiceOverEnabled
        #endif
    }

    /// How long an undo stays offered: longer while VoiceOver has to reach the button.
    static var undoSeconds: Double { voiceOver ? 15 : 5 }
}

/// *Send feedback…* (UI.md "Feedback"): the mail app with the email filled in. Where nothing opens `mailto:`, the
/// address and details go on the clipboard instead (a plain copy: nothing in them is secret), and a toast says so.
@MainActor
enum Feedback {
    static func send(_ model: AppModel) {
        let info = Bundle.main.infoDictionary
        #if os(iOS)
        let platform = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
        let os = "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)"
        #else
        let platform = "Mac"
        let v = ProcessInfo.processInfo.operatingSystemVersion
        let os = "macOS \(v.majorVersion).\(v.minorVersion).\(v.patchVersion)"
        #endif
        let mail = feedback(
            platform: platform, version: info?["CFBundleShortVersionString"] as? String ?? "", build: info?["CFBundleVersion"] as? String ?? "",
            os: os, device: hardware, language: Locale.preferredLanguages.first ?? "", servers: model.known.map(\.server))
        guard let url = URL(string: mail.url) else { return }
        let copy = {
            #if os(iOS)
            UIPasteboard.general.string = mail.text
            #else
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(mail.text, forType: .string)
            #endif
            model.flash(t("No mail app opened, so the address and details are copied: paste them into an email."), icon: "doc.on.clipboard", long: true)
        }
        #if os(iOS)
        UIApplication.shared.open(url) { ok in if !ok { copy() } }
        #else
        if !NSWorkspace.shared.open(url) { copy() }
        #endif
    }

    /// The model (`iPhone17,1`, `Mac15,3`), never the name the person gave the device.
    private static var hardware: String {
        #if os(iOS)
        if let sim = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return sim }
        var u = utsname()
        uname(&u)
        return withUnsafeBytes(of: &u.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        #else
        var size = 0
        sysctlbyname("hw.model", nil, &size, nil, 0)
        var bytes = [UInt8](repeating: 0, count: size)
        sysctlbyname("hw.model", &bytes, &size, nil, 0)
        return String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
        #endif
    }
}

/// The *Feedback* button: in the item list's toolbar, the iPad's sidebar and the Mac's toolbar.
struct FeedbackButton: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        Button { Feedback.send(model) } label: { Label("Feedback", systemImage: "bubble.left") }
            .help("Send feedback")
    }
}

/// The small *Send feedback* link under the first-run and unlock screens, where people get stuck.
struct FeedbackLink: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        Button("Send feedback") { Feedback.send(model) }
            .buttonStyle(.plain)
            .font(.footnote)
            .foregroundStyle(Palette.muted)
    }
}

/// Copied secrets leave the clipboard after a while, stay on this device (no
/// Universal Clipboard) and are marked concealed. Locking and quitting clear them.
@MainActor
enum Clipboard {
    /// The pasteboard's change count right after our last copy.
    private static var ours: Int?

    /// `lockClears`: false for what must outlive a lock, such as recovery codes on their way to the Notes app.
    /// False when the clipboard didn't take it.
    @discardableResult
    static func copy(_ text: String, seconds: Int, lockClears: Bool = true) -> Bool {
        #if os(iOS)
        let copied = true
        UIPasteboard.general.setItems([[UTType.utf8PlainText.identifier: text]], options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(TimeInterval(seconds))])
        ours = lockClears ? UIPasteboard.general.changeCount : nil
        #else
        let pb = NSPasteboard.general
        pb.prepareForNewContents(with: .currentHostOnly)
        let copied = pb.setString(text, forType: .string)
        // Clipboard managers keep neither a concealed nor a transient copy (nspasteboard.org).
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        let count = pb.changeCount
        ours = lockClears ? count : nil
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(seconds)) {
            if pb.changeCount == count { pb.clearContents() }
        }
        #endif
        Haptics.tap()
        return copied
    }

    /// An item link: nothing secret, so it's copied like any text and stays.
    static func copyLink(_ link: String) {
        #if os(iOS)
        UIPasteboard.general.string = link
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(link, forType: .string)
        #endif
        ours = nil
        Haptics.tap()
    }

    /// Remove what we copied, unless something else was copied since.
    static func clear() {
        #if os(iOS)
        if UIPasteboard.general.changeCount == ours { UIPasteboard.general.items = [] }
        #else
        if NSPasteboard.general.changeCount == ours { NSPasteboard.general.clearContents() }
        #endif
        ours = nil
    }
}

/// When someone last used the app: auto-lock counts from here, so an iPad on a
/// stand or a Mac left on another app still locks.
@MainActor
enum Activity {
    private(set) static var last = Date()
    /// Called when the app has gone unused for `Guard.idleLimit`; true if it locked.
    static var onIdle: () -> Bool = { false }

    /// Someone used the app. The first use after too long locks instead (a
    /// timer may not have fired while the app was away or napping). True if it
    /// locked: that event mustn't reach the screen that's going away.
    @discardableResult
    static func touch() -> Bool {
        let locked = check()
        last = Date()
        return locked
    }

    /// Unlocked: count from now.
    static func reset() { last = Date() }

    @discardableResult
    static func check() -> Bool {
        Date().timeIntervalSince(last) >= Guard.idleLimit && onIdle()
    }

    /// Start counting touches, typing, VoiceOver moves and clicks (once).
    static func watch() {
        #if os(iOS)
        for name in [UITextField.textDidChangeNotification, UITextView.textDidChangeNotification, UIAccessibility.elementFocusedNotification] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in _ = MainActor.assumeIsolated { touch() } }
        }
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { TouchWatcher.install() }
        }
        #else
        NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel]) { e in
            MainActor.assumeIsolated { touch() } ? nil : e
        }
        #endif
    }
}

#if os(iOS)
import UIKit.UIGestureRecognizerSubclass

/// Sees every touch in a window (sheets included) without taking any.
final class TouchWatcher: UIGestureRecognizer, UIGestureRecognizerDelegate {
    static func install() {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for w in scene.windows where !(w.gestureRecognizers ?? []).contains(where: { $0 is TouchWatcher }) {
                let g = TouchWatcher()
                g.cancelsTouchesInView = false
                g.delaysTouchesBegan = false
                g.delaysTouchesEnded = false
                g.delegate = g
                w.addGestureRecognizer(g)
            }
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        Activity.touch()
        state = .failed
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
}

/// Covers everything, sheets and alerts included, in the app switcher and while
/// the screen is recorded or mirrored: its own window above them all.
@MainActor
enum PrivacyCover {
    private static var windows: [UIWindow] = []

    /// Recording or mirroring the screen, with "hide while sharing" on.
    static var capturedHidden: Bool { UIScreen.main.isCaptured && UserDefaults.standard.bool(forKey: Prefs.hideOnShare) }

    /// Each window scene is covered on its own (iPad has several).
    static func set(_ scene: UIWindowScene?, _ on: Bool) {
        guard let scene else { return }
        windows.removeAll { $0.windowScene == nil }
        if let w = windows.first(where: { $0.windowScene === scene }) {
            w.isHidden = !on
        } else if on {
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            w.rootViewController = UIHostingController(rootView: CoverView())
            w.isHidden = false
            windows.append(w)
        }
    }

    static func refresh() {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            set(scene, scene.activationState != .foregroundActive || capturedHidden)
        }
    }
}

struct CoverView: View {
    var body: some View {
        ZStack {
            Palette.bg
            Wordmark()
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    /// Third-party keyboards could read the Secret Key, revealed passwords and codes.
    func application(_ application: UIApplication, shouldAllowExtensionPointIdentifier id: UIApplication.ExtensionPointIdentifier) -> Bool {
        id != .keyboard
    }
}
#else
/// Keeps its window out of screenshots and screen sharing, whatever the setting.
struct NoCapture: NSViewRepresentable {
    /// Windows that stay hidden even with "hide while sharing" off.
    @MainActor private static let always = NSHashTable<NSWindow>.weakObjects()

    func makeNSView(context: Context) -> NSView {
        let v = NSView()
        DispatchQueue.main.async { v.window.map(NoCapture.hide) }
        return v
    }

    func updateNSView(_ v: NSView, context: Context) { v.window.map(NoCapture.hide) }

    @MainActor private static func hide(_ w: NSWindow) {
        always.add(w)
        w.sharingType = .none
    }

    /// Every window as the setting says. (None yet while the app starts, when a change of settings may come before `NSApp`.)
    @MainActor static func apply() {
        guard let NSApp else { return }
        let hide = UserDefaults.standard.bool(forKey: Prefs.hideOnShare)
        for w in NSApp.windows { w.sharingType = hide || always.contains(w) ? .none : .readOnly }
    }
}
#endif

import UniformTypeIdentifiers

/// The inbox count on the app icon, kept while locked (the count stays from the
/// last sync). The Mac's Dock shows it without asking; iOS needs permission to
/// badge the icon, asked in the Inbox once something is in it.
@MainActor
enum AppBadge {
    static func show(_ n: Int) {
        #if os(macOS)
        NSApp.dockTile.badgeLabel = n > 0 ? "\(n)" : nil
        #else
        UNUserNotificationCenter.current().setBadgeCount(n)
        #endif
    }

    #if os(iOS)
    /// Whether the icon may show a badge (asked only with something to count).
    static func ask(_ n: Int) async -> Bool {
        guard n > 0 else { return false }
        // With alerts too: iOS asks only once, and the Inbox's Ask-me-first sessions post notifications (`Approvals`).
        return (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])) == true
    }
    #endif
}

/// Your agents' sessions waiting in the Inbox (UI.md "Inbox"), one notification each, which opens the Inbox. They go
/// when answered, gone, or the app locks. Permission is asked when the first one shows.
@MainActor
final class Approvals: NSObject, UNUserNotificationCenterDelegate {
    private static let shared = Approvals()
    /// Asking for permission, once: every notification waits for the answer.
    private static var permission: Task<Void, Never>?
    /// Sessions already shown since launch: an unlock reads them again, and the person is in the app then.
    private static var shown = Set<String>()
    private weak var model: AppModel?

    static func start(_ model: AppModel) {
        shared.model = model
        UNUserNotificationCenter.current().delegate = shared
        // Left over from a run that ended unlocked (killed, crashed): this one starts locked, with nothing waiting yet.
        clear()
    }

    static func post(_ a: AgentApproval) {
        guard !shown.contains(a.id) else { return }
        let c = UNUserNotificationCenter.current()
        let n = UNMutableNotificationContent()
        #if os(iOS)
        // No names: suspended in the background, the app may not get to take it away before the device locks.
        n.title = t("Ask me first")
        #else
        n.title = a.vaultName.isEmpty ? t("{name} asks to open a vault", ["name": a.agent]) : t("{name} asks to open {vault}", ["name": a.agent, "vault": vaultName(a.vaultName)])
        #endif
        n.body = t("Allow or turn down this session in Plaintext's Inbox.")
        n.sound = .default
        let r = UNNotificationRequest(identifier: "approval-\(a.id)", content: n, trigger: nil)
        let ask = permission ?? Task { _ = try? await c.requestAuthorization(options: [.alert, .sound, .badge]) }
        permission = ask
        Task {
            await ask.value
            // Answered, gone or locked while the person was deciding.
            guard let m = shared.model, !m.locked, m.waiting(a.id), shown.insert(a.id).inserted else { return }
            try? await c.add(r)
            // Locked or answered while it was being added: lock clears only what was there by then.
            if let m = shared.model, m.locked || !m.waiting(a.id) { withdraw([a.id]) }
        }
    }

    static func withdraw(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        let c = UNUserNotificationCenter.current()
        c.removePendingNotificationRequests(withIdentifiers: ids.map { "approval-\($0)" })
        c.removeDeliveredNotifications(withIdentifiers: ids.map { "approval-\($0)" })
    }

    /// Plaintext posts nothing else.
    static func clear() {
        let c = UNUserNotificationCenter.current()
        c.removeAllPendingNotificationRequests()
        c.removeAllDeliveredNotifications()
    }

    /// Also while Plaintext is in front: on iOS that's the only time it asks.
    // The completion-handler forms, answered on the main thread: the async ones may finish off it, which UIKit traps.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .list, .sound])
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping () -> Void) {
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                Approvals.shared.model?.showInbox = true
                #if os(macOS)
                MainWindow.show()
                #endif
            }
            completionHandler()
        }
    }
}

/// A revealed password. A double tap or double-click selects all of it, not
/// just the run between two symbols, so Copy can't take a fragment (#1208).
#if os(iOS)
struct RevealedPassword: UIViewRepresentable {
    let title: String
    @Binding var text: String

    /// Copy and Cut select everything first; a double tap's selection widens
    /// to the whole password as it's made, so the edit menu shows it.
    final class Field: UITextField, UITextFieldDelegate {
        var changed: (String) -> Void = { _ in }

        override func copy(_ sender: Any?) {
            selectedTextRange = textRange(from: beginningOfDocument, to: endOfDocument)
            super.copy(sender)
        }

        override func cut(_ sender: Any?) {
            selectedTextRange = textRange(from: beginningOfDocument, to: endOfDocument)
            super.cut(sender)
        }

        func textFieldDidChangeSelection(_ field: UITextField) {
            // Every text change moves the selection, undo too, which sends no .editingChanged.
            changed(text ?? "")
            // Not while a keyboard is composing (marked text): that would commit it mid-word.
            guard markedTextRange == nil, let r = selectedTextRange, !r.isEmpty,
                  compare(r.start, to: beginningOfDocument) != .orderedSame || compare(r.end, to: endOfDocument) != .orderedSame
            else { return }
            selectedTextRange = textRange(from: beginningOfDocument, to: endOfDocument)
        }

        @objc func edited() { changed(text ?? "") }
    }

    func makeUIView(context: Context) -> Field {
        let f = Field()
        f.delegate = f
        f.placeholder = title
        f.accessibilityLabel = title
        f.textContentType = .oneTimeCode // out of AutoFill: no "Strong Password" or saving it (ItemEditor); SwiftUI's modifier doesn't reach here
        f.font = UIFontMetrics(forTextStyle: .body).scaledFont(for: .monospacedSystemFont(ofSize: 17, weight: .regular))
        f.adjustsFontForContentSizeCategory = true
        f.autocapitalizationType = .none
        f.autocorrectionType = .no
        f.spellCheckingType = .no
        f.smartDashesType = .no
        f.smartQuotesType = .no
        f.smartInsertDeleteType = .no
        f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        f.setContentHuggingPriority(.defaultLow, for: .horizontal)
        f.addTarget(f, action: #selector(Field.edited), for: .editingChanged)
        f.addTarget(f, action: #selector(UIResponder.resignFirstResponder), for: .editingDidEndOnExit)
        return f
    }

    func updateUIView(_ f: Field, context: Context) {
        f.changed = { if text != $0 { text = $0 } }
        if f.text != text { f.text = text }
    }
}
#else
struct RevealedPassword: View {
    let title: String
    @Binding var text: String

    var body: some View {
        if #available(macOS 15, *) {
            WholeSelection(title: title, text: $text)
        } else {
            // ponytail: macOS 14 has no selection binding and keeps word selection; an NSTextField subclass if it matters.
            TextField(title, text: $text)
        }
    }
}

/// Any selection widens to the whole password.
@available(macOS 15, *)
private struct WholeSelection: View {
    let title: String
    @Binding var text: String
    @State private var selection: TextSelection?

    var body: some View {
        TextField(title, text: $text, selection: $selection)
            .onChanged(of: selection) { _, new in
                // SwiftUI reads these indices as UTF-16 offsets: compare and build them
                // on a UTF-16 copy. A selection from before the password changed may
                // point past its end.
                let s = NSString(string: text) as String
                let all = s.startIndex..<s.endIndex
                guard case .selection(let r)? = new?.indices, !r.isEmpty, r.upperBound <= s.endIndex, r != all else { return }
                selection = TextSelection(range: all)
            }
    }
}
#endif
