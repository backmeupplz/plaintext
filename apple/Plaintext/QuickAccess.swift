#if os(macOS)
import AppKit
import Carbon.HIToolbox
import Combine
import SwiftUI

/// Quick Access: a shortcut in any app (Settings → Quick Access) or the menu bar icon opens a search over every
/// unlocked account above the app in front, without taking it out of the front (a non-activating panel). Return types
/// the chosen login's username, Tab and password into that app (Auto-Type) and ⌘Return its one-time code; ⌘C, ⇧⌘C and
/// ⌥⌘C copy the password, username and code, and ⌘O opens the item in the main window. Opened over Plaintext itself,
/// Return copies the password. Locked, it offers Touch ID or the main window and shows nothing else. It closes when it
/// loses the focus, after an action, with Escape and when Plaintext locks, and keeps nothing drawn while hidden.
@MainActor
final class QuickAccess: NSObject, ObservableObject, NSWindowDelegate {
    static private(set) var shared: QuickAccess?

    let model: AppModel
    private var panel: Panel!
    @Published var query = "" { didSet { fill() } }
    @Published private(set) var rows: [ItemSummary] = []
    @Published var selected: String?
    /// Why nothing was typed, said in the window.
    @Published var note: String?
    /// The app in front when it opened, which Return types into; nil over Plaintext itself.
    @Published private(set) var target: NSRunningApplication?
    /// That app's front window then, and all its windows: Return types nothing once another of them has the front
    /// (windows it opens later, such as a suggestions list under the field, don't count).
    private var targetWindow: Int?
    private var targetWindows: Set<Int> = []
    /// Counts the times it opened: a type waiting for the keys to be let go is dropped once it opens again.
    @Published private(set) var opened = 0
    private(set) var open = false
    /// Auto-Type is at it, over the app below: `done` locks after it, not halfway through a password.
    private(set) var typing = false
    /// A Touch ID prompt is up: losing the focus to it isn't leaving.
    private var prompting = false

    private final class Panel: NSPanel {
        override var canBecomeKey: Bool { true }
        override var canBecomeMain: Bool { false }
    }

    static func start(_ model: AppModel) {
        guard shared == nil else { return }
        // Not in unit tests, nor in the screenshot runs: they'd hold the shortcut on the Mac they run on.
        let env = ProcessInfo.processInfo.environment
        guard env["XCTestConfigurationFilePath"] == nil, env["PT_SHOTS"] == nil else { return }
        shared = QuickAccess(model)
        HotKey.apply()
    }

    private init(_ model: AppModel) {
        self.model = model
        super.init()
        let p = Panel(contentRect: NSRect(x: 0, y: 0, width: 560, height: 440), styleMask: [.titled, .fullSizeContentView, .nonactivatingPanel], backing: .buffered, defer: true)
        p.titlebarAppearsTransparent = true
        p.titleVisibility = .hidden
        for b in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] { p.standardWindowButton(b)?.isHidden = true }
        p.title = t("Plaintext Quick Access")
        p.isFloatingPanel = true
        p.level = .floating
        p.hidesOnDeactivate = false
        p.isReleasedWhenClosed = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        p.delegate = self
        p.contentView = NSHostingView(rootView: QuickAccessView().environmentObject(self).environmentObject(model).tint(Palette.accent))
        panel = p
        // An unlock or a sync shows the new items. (A lock closes it: `AppModel.lock`.)
        onChanges({ [weak self] in _ = self?.model.items }) { [weak self] in self?.fill() }
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] e in
            guard let self, e.window === self.panel else { return e }
            return self.key(e) ? nil : e
        }
    }

    var usable: Bool { !model.locked && !model.onboarding && !model.known.isEmpty }

    /// Open over the app in front, or bring it back with its search.
    func show() {
        // Overdue (the idle timer may not have fired in the background): it locks first, then opens locked.
        Activity.touch()
        if !open {
            let front = NSWorkspace.shared.frontmostApplication
            target = front?.processIdentifier == ProcessInfo.processInfo.processIdentifier ? nil : front
            let ws = target.map { AutoType.windows(of: $0.processIdentifier) } ?? []
            targetWindow = ws.first
            targetWindows = Set(ws)
            query = ""
            note = nil
            selected = nil
            opened += 1
            place()
        }
        open = true
        fill()
        NoCapture.apply()
        panel.makeKeyAndOrderFront(nil)
        // The shortcut means "I want an item": a locked Plaintext asks Touch ID right away.
        if model.locked, canUnlock, !model.unlocking { unlock() }
    }

    func hide() {
        guard open else { return }
        open = false
        // Nothing of the vaults stays drawn in a hidden window.
        rows = []
        query = ""
        note = nil
        panel.orderOut(nil)
    }

    /// Esc, or another window came to the front: that's leaving Plaintext ("Immediately" locks).
    private func leave() {
        hide()
        model.lockIfLeft()
    }

    /// Done in the app below (a copy, a type): "Immediately" locks, keeping what was just copied, as on Windows.
    private func done() {
        model.lockIfLeft(keepClipboard: true)
    }

    func windowDidResignKey(_ n: Notification) {
        if open && !prompting { leave() }
    }

    /// Centered on the screen with the pointer, a fifth of the way down.
    private func place() {
        let screen = NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? NSScreen.main
        guard let area = screen?.visibleFrame else { return panel.center() }
        let size = panel.frame.size
        panel.setFrameOrigin(NSPoint(x: area.midX - size.width / 2, y: area.maxY - area.height / 5 - size.height))
    }

    var canUnlock: Bool {
        !model.onboarding && Biometrics.available && UserDefaults.standard.bool(forKey: Prefs.biometrics) && model.known.contains(where: Keychain.hasSession)
    }

    func unlock() {
        guard !model.unlocking else { return }
        prompting = true
        Task {
            await model.unlockWithBiometrics()
            prompting = false
            // The prompt took the focus: give it back so typing goes on in the search, unless another app came to the front meanwhile.
            guard open else { return }
            if NSWorkspace.shared.frontmostApplication == target || target == nil { panel.makeKeyAndOrderFront(nil) } else { leave() }
        }
    }

    func openMain() {
        hide()
        MainWindow.show()
    }

    private func fill() {
        guard open, usable else { return rows = [] }
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        // Logins and anything else with something to copy; it's for finding one fast.
        rows = Array(model.core.items(account: nil, vault: nil, query: q, archived: false).filter { $0.hasUsername || $0.hasPassword || $0.hasTotp }.prefix(30))
        if !rows.contains(where: { $0.key == selected }) { selected = rows.first?.key }
    }

    private var current: ItemSummary? { rows.first { $0.key == selected } }

    private func move(_ by: Int) {
        guard !rows.isEmpty else { return }
        let at = rows.firstIndex { $0.key == selected } ?? 0
        selected = rows[min(max(at + by, 0), rows.count - 1)].key
    }

    /// The keys, before the search field sees them. True: handled.
    private func key(_ e: NSEvent) -> Bool {
        // The search's input method (Japanese, Chinese) is composing: Return, Escape and the arrows are its own.
        if let f = panel.firstResponder as? NSTextView, f.hasMarkedText() { return false }
        // The first key after the idle time locks instead (the panel then closes).
        if Activity.touch() { return true }
        let mods = e.modifierFlags.intersection([.command, .shift, .option, .control])
        switch Int(e.keyCode) {
        case kVK_Escape:
            leave()
            return true
        case kVK_DownArrow, kVK_UpArrow:
            guard mods.isEmpty, usable else { return false }
            move(Int(e.keyCode) == kVK_DownArrow ? 1 : -1)
            return true
        case kVK_Return, kVK_ANSI_KeypadEnter:
            guard usable else { return false }
            // A held Return acts once.
            if !e.isARepeat { primary(mods) }
            return true
        default:
            break
        }
        guard mods.contains(.command) else { return false }
        // The letter: the layout's, or on a non-Latin one (Cyrillic, Greek) the key's place, as the menus do.
        let typed = e.charactersIgnoringModifiers?.lowercased() ?? ""
        let ch = typed.count == 1 && typed.unicodeScalars.allSatisfy(\.isASCII) ? typed
            : [kVK_ANSI_C: "c", kVK_ANSI_O: "o", kVK_ANSI_A: "a", kVK_ANSI_V: "v", kVK_ANSI_X: "x", kVK_ANSI_Z: "z"][Int(e.keyCode)] ?? ""
        let editing = panel.firstResponder is NSTextView
        // ⌘C with text selected in the search copies that text, and the search's editing keys work, as anywhere else.
        if editing && ["a", "v", "x", "z"].contains(ch) { return false }
        // Copied here: the main menu's Copy would take the main window's item if the panel weren't its key window.
        if ch == "c", mods == [.command], let f = panel.firstResponder as? NSTextView, f.selectedRange().length > 0 {
            f.copy(nil)
            return true
        }
        // Every other ⌘ key stops here: the main menu's would act on the main window's item (⌘C, ⌘E, ⌘N).
        if usable, let s = current, let a = QuickAccess.action(for: ch == "c" ? .c : ch == "o" ? .o : .other, mods, target != nil, s) {
            run(a, s)
        } else if mods == [.command] && ch == "w" {
            leave()
        } else if mods == [.command] && ch == "q" {
            return false
        } else {
            NSSound.beep()
        }
        return true
    }

    /// Return's action on the selected item (a double-click's too).
    func primary(_ mods: NSEvent.ModifierFlags = []) {
        if let s = current { QuickAccess.action(for: .return, mods, target != nil, s).map { run($0, s) } }
    }

    enum Key { case `return`, c, o, other }
    enum Action: Equatable { case type(code: Bool), copy(String), openItem }

    /// What a key does to the selected item (`typing`: opened over another app).
    nonisolated static func action(for key: Key, _ mods: NSEvent.ModifierFlags, _ typing: Bool, _ s: ItemSummary) -> Action? {
        let login = s.hasUsername || s.hasPassword
        switch (key, mods) {
        case (.return, []):
            if typing { return login ? .type(code: false) : s.hasTotp ? .type(code: true) : nil }
            return s.hasPassword ? .copy("password") : .openItem
        case (.return, [.command]): return typing && s.hasTotp ? .type(code: true) : nil
        case (.c, [.command]): return s.hasPassword ? .copy("password") : nil
        case (.c, [.command, .shift]): return s.hasUsername ? .copy("username") : nil
        case (.c, [.command, .option]): return s.hasTotp ? .copy("totp") : nil
        case (.o, [.command]): return .openItem
        default: return nil
        }
    }

    func run(_ a: Action, _ s: ItemSummary) {
        switch a {
        case .copy(let field):
            hide()
            model.copyField(s.ref, field, quick: true)
            done()
        case .openItem:
            model.nav = .all
            model.query = ""
            model.selection = s.key
            openMain()
        case .type(let code):
            type(s, code: code)
        }
    }

    /// Auto-Type: wait for Return and the modifiers to be let go (a held ⌘ would make the keys shortcuts there), close,
    /// and type into the app below, which never left the front. What goes wrong before it closes is said in the window.
    private func type(_ s: ItemSummary, code: Bool) {
        guard let app = target else { return }
        let opened = self.opened
        let name = app.localizedName ?? ""
        Task {
            for _ in 0..<60 where AutoType.held() { try? await Task.sleep(for: .milliseconds(50)) }
            // It closed (or opened again over another app), or Plaintext locked: nothing typed.
            guard open, self.opened == opened, usable else { return }
            if AutoType.held() { return note = t("A key was still held, so Plaintext typed nothing. Let go of it and try again.") }
            if app.isTerminated { return note = name.isEmpty ? t("Plaintext typed nothing, because the app you were in has closed.") : t("Plaintext typed nothing, because {name} has closed.", ["name": name]) }
            typing = true
            defer { typing = false }
            hide()
            // Asked the first time it would type; after that the switch is in System Settings.
            guard AutoType.allowed else { AutoType.ask(); return done() }
            if !app.isActive { app.activate() }
            for _ in 0..<40 where NSWorkspace.shared.frontmostApplication != app { try? await Task.sleep(for: .milliseconds(50)) }
            // The window below gets the keyboard back as this one goes.
            try? await Task.sleep(for: .milliseconds(100))
            let inFront = { NSWorkspace.shared.frontmostApplication == app && AutoType.windows(of: app.processIdentifier).first(where: self.targetWindows.contains) == self.targetWindow }
            guard inFront() else { NSSound.beep(); return done() }
            // Read only now: a one-time code is the current one, and nothing is typed if Plaintext locked meanwhile.
            guard !model.locked, let d = try? model.core.item(account: s.accountId, vault: s.vaultId, id: s.id) else { return done() }
            let keys = code ? AutoType.strokes(totpCode(spec: d.totp)?.code ?? "", "") : AutoType.strokes(s.hasUsername ? d.username : "", s.hasPassword ? d.password : "")
            // Stops if Quick Access opens again, another window comes to the front, a modifier is pressed (⌘ would make
            // the next character a shortcut there) or Plaintext locks.
            for k in keys {
                guard self.opened == opened, !model.locked, !AutoType.modifiers(), inFront() else { NSSound.beep(); break }
                AutoType.post(k)
                try? await Task.sleep(for: .milliseconds(4))
            }
            done()
        }
    }
}

/// Typing into another app with the system's keyboard events, which need the Accessibility permission.
enum AutoType {
    enum Stroke: Equatable { case text(String), tab, enter }

    /// The username, Tab, then the password, as KeePass types them by default, without pressing Enter: the person
    /// submits the form. A login with only one of them types just that one. Characters go as themselves (any language
    /// or keyboard layout); a tab or a line break in the text presses the key.
    static func strokes(_ username: String, _ password: String) -> [Stroke] {
        func add(_ text: String) -> [Stroke] {
            text.map { c in c == "\t" ? .tab : c.isNewline ? .enter : .text(String(c)) }
        }
        return add(username) + (username.isEmpty || password.isEmpty ? [] : [.tab]) + add(password)
    }

    static var allowed: Bool { CGPreflightPostEventAccess() }

    /// An app's ordinary windows on screen, front to back, by number (numbers, owners and sizes need no screen-recording
    /// permission). Small and invisible ones (suggestion lists, status bubbles) aren't the window being typed into.
    // ponytail: a size heuristic; the sandbox has no Accessibility API for another app's focused window.
    static func windows(of pid: pid_t) -> [Int] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        return list.compactMap { w in
            guard (w[kCGWindowOwnerPID as String] as? Int) == Int(pid), (w[kCGWindowLayer as String] as? Int) == 0,
                  (w[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                  let b = (w[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }),
                  b.width >= 300, b.height >= 200 else { return nil }
            return w[kCGWindowNumber as String] as? Int
        }
    }

    /// The system asks once; later, its Accessibility settings open.
    @MainActor static func ask() {
        if UserDefaults.standard.bool(forKey: Prefs.askedToType) {
            NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!)
        } else {
            UserDefaults.standard.set(true, forKey: Prefs.askedToType)
            CGRequestPostEventAccess()
        }
    }

    /// Return (either one) or a modifier is down.
    static func held() -> Bool {
        let s = CGEventSourceStateID.combinedSessionState
        return CGEventSource.keyState(s, key: CGKeyCode(kVK_Return)) || CGEventSource.keyState(s, key: CGKeyCode(kVK_ANSI_KeypadEnter)) || modifiers()
    }

    static func modifiers() -> Bool {
        !CGEventSource.flagsState(.combinedSessionState).intersection([.maskCommand, .maskShift, .maskAlternate, .maskControl]).isEmpty
    }

    static func post(_ k: Stroke) {
        let src = CGEventSource(stateID: .hidSystemState)
        let (code, text): (Int, [UniChar]) = switch k {
        case .tab: (kVK_Tab, [])
        case .enter: (kVK_Return, [])
        case .text(let c): (0, Array(c.utf16))
        }
        for down in [true, false] {
            guard let e = CGEvent(keyboardEventSource: src, virtualKey: CGKeyCode(code), keyDown: down) else { continue }
            e.flags = []
            if !text.isEmpty { e.keyboardSetUnicodeString(stringLength: text.count, unicodeString: text) }
            e.post(tap: .cghidEventTap)
        }
    }
}

/// Quick Access's shortcut in any app, through Carbon's hot keys: no permission needed, sandbox or not.
@MainActor
enum HotKey {
    /// Settings → Quick Access's choices (the Windows app's two, in Mac keys); anything else is off.
    static let choices: [(name: String, mods: Int)] = [("⇧⌘Space", shiftKey | cmdKey), ("⌃⇧Space", controlKey | shiftKey)]
    static let off = "Off"
    private static var ref: EventHotKeyRef?
    private static var handler: EventHandlerRef?
    /// The system refused the chosen keys: another app has them.
    private(set) static var taken = false

    static func apply() {
        if let ref { UnregisterEventHotKey(ref) }
        ref = nil
        taken = false
        guard QuickAccess.shared != nil, let c = choices.first(where: { $0.name == UserDefaults.standard.string(forKey: Prefs.quickAccessKey) }) else { return }
        if handler == nil {
            var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
            InstallEventHandler(GetApplicationEventTarget(), { _, _, _ in
                DispatchQueue.main.async { MainActor.assumeIsolated { QuickAccess.shared?.show() } }
                return noErr
            }, 1, &spec, nil, &handler)
        }
        taken = RegisterEventHotKey(UInt32(kVK_Space), UInt32(c.mods), EventHotKeyID(signature: 0x504C_5458, id: 1), GetApplicationEventTarget(), 0, &ref) != noErr
    }
}

/// The main window, which the menu bar icon and Quick Access bring back, and what closing it does
/// (Settings → Quick Access): quit, lock, or stay unlocked in the background so paired browsers keep filling.
@MainActor
enum MainWindow {
    private static let windows = NSHashTable<NSWindow>.weakObjects()
    /// Opens a new one once they've all closed (SwiftUI's, kept from a view).
    static var openNew: OpenWindowAction?
    /// The keyboard is in one of them, not in a sheet or another window.
    static var isKey: Bool { NSApp.keyWindow.map { windows.contains($0) } ?? false }

    private static var started = false
    /// The app the person was in before this one, which `stepAside` goes back to.
    private static var previous: NSRunningApplication?
    /// `stepAside` is leaving: "Immediately" locks, but keeps what was just copied.
    static var leavingToPaste = false

    /// *Minimize after copying*, and an unlock the browser asked for: out of the way. Minimizing the only window leaves Plaintext the active app, so the one
    /// before it comes back to the front, ready for a paste. (A full-screen window can't minimize; its space goes.)
    /// `hide`: it had no window on screen before, so it goes without one in the Dock.
    static func stepAside(hide: Bool = false) {
        if hide {
            NSApp.hide(nil)
        } else {
            for w in windows.allObjects where w.isVisible && !w.styleMask.contains(.fullScreen) { w.miniaturize(nil) }
        }
        guard let app = previous.flatMap({ $0.isTerminated ? nil : $0 }) ?? behind() else { return }
        leavingToPaste = app.activate(from: .current)
    }

    /// A minimized window back out of the Dock; false when there is none.
    static func fromDock() -> Bool {
        guard let w = windows.allObjects.first(where: \.isMiniaturized) else { return false }
        w.deminiaturize(nil)
        w.makeKeyAndOrderFront(nil)
        return true
    }

    /// Whose windows are on screen, from the front; only those at an app's own level with `apps`.
    static func onScreen(apps: Bool = false) -> [pid_t] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        return list.filter { !apps || $0[kCGWindowLayer as String] as? Int == 0 }.compactMap { $0[kCGWindowOwnerPID as String] as? pid_t }
    }

    /// The app whose window is next on screen: Plaintext was just opened, so nothing else has been in front since.
    private static func behind() -> NSRunningApplication? {
        onScreen(apps: true).lazy.compactMap(NSRunningApplication.init(processIdentifier:))
            .first { $0 != .current && $0.activationPolicy == .regular }
    }

    static func start(_ model: AppModel) {
        guard !started else { return }
        started = true
        // The menu bar's own apps and the login window aren't where one pastes.
        let note = { (app: NSRunningApplication?) in
            if let app, app != .current, app.activationPolicy == .regular { previous = app }
        }
        note(NSWorkspace.shared.frontmostApplication)
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didDeactivateApplicationNotification, object: nil, queue: .main) { n in
            let app = n.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
            MainActor.assumeIsolated { note(app) }
        }
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { n in
            MainActor.assumeIsolated {
                guard let w = n.object as? NSWindow, windows.contains(w) else { return }
                windows.remove(w)
                guard windows.allObjects.isEmpty else { return }
                QuickAccess.shared?.hide()
                let d = UserDefaults.standard
                if !d.bool(forKey: Prefs.keepRunning) {
                    MacDelegate.quit()
                } else if d.bool(forKey: Prefs.lockOnClose) || d.integer(forKey: Prefs.autoLockMinutes) == 0 {
                    // "Immediately" locks here too, as leaving the app does.
                    model.lock()
                }
            }
        }
    }

    static func show() {
        NSApp.activate()
        if let w = windows.allObjects.first {
            if w.isMiniaturized { w.deminiaturize(nil) }
            w.makeKeyAndOrderFront(nil)
        } else if let openNew {
            openNew(id: "main")
        } else {
            // A reopen event makes one when no window is open.
            Upgrade.openSelf()
        }
    }

    /// Marks the window it's in as a main window.
    struct Mark: NSViewRepresentable {
        final class View: NSView {
            override func viewDidMoveToWindow() {
                super.viewDidMoveToWindow()
                window.map { MainWindow.windows.add($0) }
            }
        }

        func makeNSView(context: Context) -> View { View() }
        func updateNSView(_ v: View, context: Context) {}
    }
}

/// The menu bar icon's menu, while Plaintext keeps running in the background.
struct MenuBarMenu: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        Button("Open Plaintext") { MainWindow.show() }
        Button("Quick Access") { QuickAccess.shared?.show() }
        Button("Lock") { model.lock() }.disabled(model.locked)
        Divider()
        Button("Quit Plaintext") { MacDelegate.quit() }
    }
}

struct QuickAccessView: View {
    @EnvironmentObject var quick: QuickAccess
    @EnvironmentObject var model: AppModel
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if quick.usable {
                TextField("Search Plaintext", text: $quick.query)
                    .textFieldStyle(.plain)
                    .font(.title3)
                    .focused($focused)
                    .accessibilityLabel("Search Plaintext")
                Divider()
                ScrollViewReader { proxy in
                    List(quick.rows, id: \.key, selection: $quick.selected) { s in
                        ItemRow(item: s).tag(s.key)
                    }
                    .contextMenu(forSelectionType: String.self, menu: { _ in EmptyView() }) { keys in
                        if let k = keys.first { quick.selected = k }
                        quick.primary()
                    }
                    .listStyle(.plain)
                    .scrollContentBackground(.hidden)
                    .overlay {
                        if quick.rows.isEmpty {
                            Text(quick.query.isEmpty ? t("No items yet") : t("Nothing matches “{query}”.", ["query": quick.query])).foregroundStyle(Palette.muted)
                        }
                    }
                    .onChange(of: quick.selected) { _, s in if let s { proxy.scrollTo(s) } }
                }
                if let note = quick.note { Text(note).font(.callout).foregroundStyle(Palette.warn) }
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(hints, id: \.self) { Text($0) }
                }
                .font(.caption)
                .foregroundStyle(Palette.muted)
                .fixedSize(horizontal: false, vertical: true)
            } else {
                locked
            }
        }
        .padding(16)
        .frame(width: 560, height: 440)
        .background(Palette.bg)
        // Each time it opens, typing goes to the search.
        .task(id: quick.opened) { focused = true }
        .onChange(of: quick.usable) { _, u in if u { focused = true } }
    }

    private var hints: [String] {
        guard let app = quick.target else {
            return [t("Return or ⌘C copies the password, ⇧⌘C the username and ⌥⌘C the one-time code. ⌘O opens the item in Plaintext.")]
        }
        let name = app.localizedName ?? ""
        var lines = [name.isEmpty ? t("Return types the login into the app you were in, and ⌘Return its one-time code.") : t("Return types the login into {name}, and ⌘Return its one-time code.", ["name": name])]
        if !AutoType.allowed { lines.append(t("Plaintext needs Accessibility access to type, and Return asks for it.")) }
        lines.append(t("⌘C copies the password, ⇧⌘C the username and ⌥⌘C the one-time code. ⌘O opens the item in Plaintext."))
        return lines
    }

    private var locked: some View {
        VStack(spacing: 12) {
            Spacer()
            let setUp = !model.known.isEmpty && !model.onboarding
            Text(setUp ? t("Plaintext is locked") : t("Plaintext isn't set up yet")).font(.title2.weight(.semibold))
            if setUp && quick.canUnlock {
                Button(t("Unlock with {name}", ["name": Biometrics.name ?? Biometrics.fallback])) { quick.unlock() }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.unlocking)
            }
            Button(setUp ? t("Open Plaintext to unlock") : t("Open Plaintext")) { quick.openMain() }
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }
}
#endif
