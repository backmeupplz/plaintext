#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// When the App Store's own rating dialog may come up (UI.md "Rating"). The two dates it needs stay on this device.
/// Android's `RatingPrompt` has the same rule.
@MainActor
enum RatingPrompt {
    private static let first = "rating.first", last = "rating.last"
    private static let day: TimeInterval = 86_400

    /// A week since the first unlock here, 10 items, and not in the last 120 days.
    static func due(now: TimeInterval, first: TimeInterval, last: TimeInterval?, items: Int) -> Bool {
        now - first >= 7 * day && items >= 10 && last.map { now - $0 >= 120 * day } ?? true
    }

    /// The app was unlocked (or just signed up): the first time counts.
    static func used() {
        let d = UserDefaults.standard
        if d.object(forKey: first) == nil { d.set(Date().timeIntervalSince1970, forKey: first) }
    }

    /// The last account left this device: the week starts over with whoever comes next, the 120 days don't.
    static func forget() { UserDefaults.standard.removeObject(forKey: first) }

    /// Whether to ask now; if so, that's the one time for 120 days.
    static func ask(items: Int) -> Bool {
        let d = UserDefaults.standard, now = Date().timeIntervalSince1970
        // (`double(forKey:)`: a test's launch argument is a string.)
        let date = { (k: String) in d.object(forKey: k) == nil ? nil : d.double(forKey: k) }
        guard sellsInApp, due(now: now, first: date(first) ?? now, last: date(last), items: items) else { return false }
        d.set(now, forKey: last)
        return true
    }

    /// The app is in front with nothing over its windows (a sheet, a dialog, the Mac's Settings).
    static var clear: Bool {
        #if os(iOS)
        let roots = UIApplication.shared.connectedScenes.filter { $0.activationState == .foregroundActive }
            .compactMap { ($0 as? UIWindowScene)?.keyWindow?.rootViewController }
        return !roots.isEmpty && roots.allSatisfy { $0.presentedViewController == nil }
        #else
        NSApp.isActive && MainWindow.isKey
        #endif
    }
}
