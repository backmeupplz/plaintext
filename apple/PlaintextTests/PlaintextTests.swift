import Combine
import Observation
import XCTest
@testable import Plaintext

/// The Swift side of the bridge: the shared formats and tools the screens rely on.
final class PlaintextTests: XCTestCase {
    /// t() and the String Catalog tools/i18n.py writes (L10n.swift): plural forms, placeholders, and each language built in.
    func testTranslations() throws {
        try XCTSkipUnless(appLanguage == "en", "the English strings, on a Mac set to English")
        XCTAssertEqual(t("{n} items", n: 1), "1 item")
        XCTAssertEqual(t("{n} items", n: 3), "3 items")
        XCTAssertEqual(t("Strength: {strength}", ["strength": "Strong"]), "Strength: Strong")
        XCTAssertEqual(t("not a key {x}", ["x": 1]), "not a key 1")
        XCTAssertEqual(t("not a key {a} {b}", ["a": "{b}", "b": "B"]), "not a key {b} B")
        XCTAssertEqual(vaultName("Family"), "Family")
        let ru = try XCTUnwrap(Bundle.main.path(forResource: "ru", ofType: "lproj").flatMap(Bundle.init(path:)))
        let form = ru.localizedString(forKey: "{n} items", value: nil, table: nil)
        XCTAssertNotEqual(String(format: form, locale: Locale(identifier: "ru"), 1), String(format: form, locale: Locale(identifier: "ru"), 5))
        XCTAssertEqual(Set(Bundle.main.localizations).intersection(languages.map(\.code)).count, languages.count)
    }

    #if os(macOS)
    /// Which running Plaintext a newer one offers to restart (Upgrade.swift).
    func testUpgrade() {
        XCTAssertTrue(Upgrade.newer("0.1.18", than: "0.1.17"))
        XCTAssertTrue(Upgrade.newer("0.1.10", than: "0.1.9"), "by number, not by text")
        XCTAssertTrue(Upgrade.newer("0.2.0", than: "0.1.99"))
        XCTAssertFalse(Upgrade.newer("0.1.18", than: "0.1.18"))
        XCTAssertFalse(Upgrade.newer("0.1.9", than: "0.1.18"))
        for earlier in [true, false] {
            XCTAssertEqual(Upgrade.move(mine: "0.1.19", its: nil, earlier: earlier), .ask, "from before it told its version")
            XCTAssertEqual(Upgrade.move(mine: "0.1.19", its: "0.1.18", earlier: earlier), .ask)
            XCTAssertEqual(Upgrade.move(mine: "0.1.18", its: "0.1.19", earlier: earlier), .forward)
        }
        XCTAssertEqual(Upgrade.move(mine: "0.1.18", its: "0.1.18", earlier: true), .forward)
        XCTAssertEqual(Upgrade.move(mine: "0.1.18", its: "0.1.18", earlier: false), .ignore, "or both would go")
    }

    /// "Immediately": leaving locks, but the unlock's own prompt taking the front isn't leaving (#1940).
    @MainActor func testLeavingLocks() throws {
        let model = try XCTUnwrap(MacDelegate.model)
        try XCTSkipIf(!model.locked || model.unlocking || model.external, "the test app has nobody signed in")
        // In the launch arguments' place, which nothing keeps: the test app's defaults may be the installed app's.
        let arguments = UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)
        func autoLock(_ minutes: Int) {
            UserDefaults.standard.setVolatileDomain(arguments.merging([Prefs.autoLockMinutes: minutes]) { $1 }, forName: UserDefaults.argumentDomain)
        }
        defer {
            model.unlocking = false
            model.external = false
            UserDefaults.standard.setVolatileDomain(arguments, forName: UserDefaults.argumentDomain)
        }
        autoLock(5)
        XCTAssertFalse(model.leavingLocks)
        autoLock(0)
        XCTAssertTrue(model.leavingLocks)
        model.unlocking = true
        XCTAssertFalse(model.leavingLocks, "the unlock's own prompt")
        model.unlocking = false
        XCTAssertTrue(model.leavingLocks, "it's over")
        model.external = true
        XCTAssertFalse(model.leavingLocks, "another prompt")
    }
    #endif

    /// Nothing runs inside the write that changed the defaults: UIKit makes one in its own once-only setup while it lays
    /// out a text field, and laying out the privacy cover right there crashed the iPhone app at launch (#1940).
    @MainActor func testDefaultsChangeWaitsItsTurn() async {
        var ran = false
        let later = expectation(description: "it runs, after the write")
        later.assertForOverFulfill = false
        let observer = Guard.onDefaultsChange { ran = true; later.fulfill() }
        defer { NotificationCenter.default.removeObserver(observer) }
        UserDefaults.standard.register(defaults: ["testDefaultsChange": true])
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: UserDefaults.standard)
        XCTAssertFalse(ran)
        await fulfillment(of: [later], timeout: 5)
    }

    /// When the App Store's rating dialog may come up (UI.md "Rating"); Android's RatingPromptTest says the same.
    @MainActor func testRatingPrompt() {
        let day = 86_400.0, now = 1000 * day
        XCTAssertTrue(RatingPrompt.due(now: now, first: now - 7 * day, last: nil, items: 10))
        XCTAssertFalse(RatingPrompt.due(now: now, first: now - 6.9 * day, last: nil, items: 10))
        XCTAssertFalse(RatingPrompt.due(now: now, first: now - 7 * day, last: nil, items: 9))
        XCTAssertFalse(RatingPrompt.due(now: now, first: 0, last: now - 119 * day, items: 500))
        XCTAssertTrue(RatingPrompt.due(now: now, first: 0, last: now - 120 * day, items: 500))
    }

    /// Dates in the system's own format, kept in one (core::dates has the rest).
    func testDates() {
        for (region, day, month) in [("en_GB", "05/12/2027", "12/2027"), ("en_US", "12/05/2027", "12/2027"), ("de_DE", "05.12.2027", "12.2027"), ("sv_SE", "2027-12-05", "2027-12"), ("th_TH", "05/12/2027", "12/2027"), ("ar_SA", "05/12/2027", "12/2027"), ("ja_JP", "2027/12/05", "2027/12")] {
            let sample = dateSample(Locale(identifier: region))
            XCTAssertEqual(dateShown(kind: "date", value: "2027-12-05", sample: sample), day, "\(region): \(sample)")
            XCTAssertEqual(dateShown(kind: "month_year", value: "2027-12", sample: sample), month, "\(region): \(sample)")
            XCTAssertEqual(dateTyped(kind: "date", text: day, sample: sample), "2027-12-05", region)
            XCTAssertEqual(dateTyped(kind: "month_year", text: month, sample: sample), "2027-12", region)
            XCTAssertEqual(dateShown(kind: "date", value: "04/05/2027", sample: sample), "04/05/2027", "one that could be two is shown as it is")
        }
    }

    /// `@Tracked` tells a reader of its own property, and only when the value changes.
    @available(iOS 17, *)
    @MainActor func testTracked() {
        final class Box: ObservableObject {
            let objectWillChange = ObservableObjectPublisher()
            @Tracked var a = 1
            @Tracked var b = 1 { didSet { set += 1 } }
            var set = 0
        }
        let box = Box()
        var told = 0
        withObservationTracking { _ = box.a } onChange: { told += 1 }
        box.b = 2
        box.a = 1
        XCTAssertEqual([told, box.b, box.set], [0, 2, 1])
        box.a = 2
        XCTAssertEqual([told, box.a], [1, 2])
    }

    /// An agent's row (UI.md "Agents"): its access in a line, its children counted, and a removed one gone.
    func testAgentRows() throws {
        try XCTSkipUnless(appLanguage == "en", "the English strings, on a Mac set to English")
        let p = AgentPolicy(contents: .use, changes: .none, tags: ["Prod"], ask: false, compare: false)
        let x = AgentAccess(vaultId: "v1", vaultName: "CI", role: .reader, expires: nil, policy: p)
        let kid = ChildAgent(name: "ci.deploy", items: ["GitHub"], level: .use, expires: nil, lastActive: nil, ask: false)
        func agent(_ access: [AgentAccess], disabled: Bool = false, children: [ChildAgent] = []) -> AgentInfo {
            AgentInfo(name: "ci", disabled: disabled, access: access, lastActive: nil, organizer: false, activity: [], moreActivity: false, children: children)
        }
        XCTAssertEqual(agentSummary(agent([x])), "CI · uses without seeing · no changes · tagged Prod")
        XCTAssertEqual(agentSummary(agent([x, x], children: [kid, kid])), "2 vaults · 2 child agents")
        XCTAssertEqual(agentSummary(agent([])), "No vaults")
        // Removed: turned off and out of every vault. Only turned off, it still shows.
        XCTAssertEqual(listed([agent([], disabled: true), agent([x], disabled: true)]).count, 1)
    }

    /// The Mac's desktop layout (Desktop.swift): the list's width, the item always selected, Getting started's step.
    func testDesktopLayout() {
        // Never dragged: a quarter of the panes, 300–420.
        XCTAssertEqual(Desktop.listWidth(saved: 0, total: 1000), 300)
        XCTAssertEqual(Desktop.listWidth(saved: 0, total: 1400), 350)
        XCTAssertEqual(Desktop.listWidth(saved: 0, total: 2400), 420)
        // Dragged: kept, but the item keeps 360 and the list 300.
        XCTAssertEqual(Desktop.listWidth(saved: 700, total: 1400), 700)
        XCTAssertEqual(Desktop.listWidth(saved: 1200, total: 1400), 1040)
        XCTAssertEqual(Desktop.listWidth(saved: 100, total: 1400), 300)
        XCTAssertEqual(Desktop.listWidth(saved: 700, total: 620), 300)

        let keys = ["a", "b", "c"]
        XCTAssertEqual(Desktop.pick(current: "b", last: "c", keys: keys, searched: false), "b")
        XCTAssertEqual(Desktop.pick(current: "x", last: "c", keys: keys, searched: false), "c")
        XCTAssertEqual(Desktop.pick(current: nil, last: nil, keys: keys, searched: false), "a")
        XCTAssertEqual(Desktop.pick(current: "b", last: "c", keys: keys, searched: true), "a")
        XCTAssertNil(Desktop.pick(current: "b", last: "c", keys: [], searched: true))
        // The Mac list's clicks: one, ⌘ adds or takes off, ⇧ a range from the anchor (either way), none without one.
        let five = ["a", "b", "c", "d", "e"]
        XCTAssertEqual(Desktop.clicked("c", picked: ["a", "b"], command: false, shift: false, anchor: "a", keys: five), ["c"])
        XCTAssertEqual(Desktop.clicked("c", picked: ["a"], command: true, shift: false, anchor: "a", keys: five), ["a", "c"])
        XCTAssertEqual(Desktop.clicked("a", picked: ["a", "c"], command: true, shift: false, anchor: "c", keys: five), ["c"])
        XCTAssertEqual(Desktop.clicked("d", picked: ["b"], command: false, shift: true, anchor: "b", keys: five), ["b", "c", "d"])
        XCTAssertEqual(Desktop.clicked("a", picked: ["c"], command: false, shift: true, anchor: "c", keys: five), ["a", "b", "c"])
        XCTAssertEqual(Desktop.clicked("d", picked: [], command: false, shift: true, anchor: "gone", keys: five), ["d"])

        XCTAssertEqual(Desktop.step(withImport: true, imported: false, items: 3, browserDismissed: false, paired: false), .importing)
        XCTAssertEqual(Desktop.step(withImport: true, imported: false, items: 20, browserDismissed: false, paired: false), .browser)
        XCTAssertEqual(Desktop.step(withImport: false, imported: false, items: 0, browserDismissed: false, paired: false), .browser)
        XCTAssertEqual(Desktop.step(withImport: true, imported: true, items: 0, browserDismissed: false, paired: true), nil)
        XCTAssertEqual(Desktop.step(withImport: true, imported: true, items: 0, browserDismissed: true, paired: false), nil)
        #if os(macOS)
        XCTAssertEqual(Desktop.searchText("g"), "g")
        XCTAssertNil(Desktop.searchText("\u{F700}")) // ↑
        XCTAssertNil(Desktop.searchText("\u{1B}")) // Escape
        XCTAssertNil(Desktop.searchText("\r"))
        #endif
    }

    /// The built-in logos (items' tiles, the Safari extension's `brandTile`): the ffi is built with `brands`, and the
    /// plain path data it gives parses (ffi's `brand_paths_plain` checks every logo is in that form), Google's colored
    /// layers too.
    @MainActor
    func testBrandTiles() throws {
        XCTAssertEqual(itemBrand(title: "Work", urls: ["https://accounts.google.com/"], kind: "login", sections: []), "google")
        let g = try XCTUnwrap(Brands.tile("google", dark: true))
        XCTAssertFalse(g.layers.isEmpty)
        for l in g.layers { XCTAssertNotNil(Brands.path(l.path)) }
        for site in ["https://telegram.org", "https://github.com", "https://netflix.com", "https://figma.com", "https://apple.com"] {
            let tile = try XCTUnwrap(Brands.tile(itemBrand(title: "", urls: [site], kind: "login", sections: []), dark: false), site)
            XCTAssertNotNil(Brands.path(tile.path), site)
        }
        XCTAssertNil(Brands.path("M1,2 A3,4"))
        XCTAssertNil(Brands.tile("", dark: false))
        let js = try XCTUnwrap(Answers.brandTile(["title": "Telegram", "urls": [String]()]) as? [String: Any])
        XCTAssertEqual(js["slug"] as? String, "telegram")
        XCTAssertNotNil(((js["dark"] as? [String: Any])?["fill"] as? String)?.range(of: "^#[0-9a-f]{6}$", options: .regularExpression))
        XCTAssertTrue(Answers.brandTile(["slug": "nope"]) is NSNull)
    }

    func testServerAddresses() throws {
        XCTAssertEqual(try serverAddress(address: "vault.example.com").url, "https://vault.example.com")
        XCTAssertTrue(try serverAddress(address: "http://192.168.1.4:7878").insecure)
        XCTAssertThrowsError(try serverAddress(address: "http://vault.example.com")) { e in
            XCTAssertTrue(errorText(e).contains("https"))
        }
    }

    func testCodesRoundTrip() throws {
        XCTAssertThrowsError(try normalizeSecretKey(secretKey: "A1-NOPE"))
        let invite = inviteLink(server: "https://vault.example.com", code: "abc.def")
        XCTAssertEqual(parseInviteLink(link: invite)?.server, "https://vault.example.com")
        XCTAssertNil(parseDeviceCode(code: "plaintext:device:nope"))
    }

    func testGeneratorAndStrength() {
        let pw = generatePassword(recipe: .random(length: 24, digits: true, symbols: true))
        XCTAssertEqual(pw.count, 24)
        XCTAssertEqual(passwordStrength(password: pw).level, 3)
        XCTAssertEqual(generatePassword(recipe: .pin(length: 6)).count, 6)
        XCTAssertEqual(passwordStrength(password: "hunter2").level, 0)
    }

    func testTemplatesAndKinds() {
        XCTAssertEqual(itemKinds().first?.id, "login")
        // A card's number says its network (DESIGN "Payment cards"), unless somebody did.
        var card = itemTemplate(kind: "card").sections
        card[0].fields[2].value = "4242424242424242"
        XCTAssertEqual(shownSections(kind: "card", sections: card)[0].fields[1].value, "Visa")
        XCTAssertEqual(itemBrand(title: "Daily", urls: [], kind: "card", sections: card), "visa")
        XCTAssertEqual(fillCardType(kind: "card", sections: card)[0].fields[1].value, "Visa")
        card[0].fields[1].value = "Company"
        XCTAssertEqual(fillCardType(kind: "card", sections: card)[0].fields[1].value, "Company")
        XCTAssertTrue(itemTemplate(kind: "card").sections.flatMap(\.fields).contains { $0.kind == "card_number" })
        XCTAssertEqual(kindIcon("wifi"), "wifi")
        XCTAssertNotNil(totpCode(spec: "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"))
    }

    func testKnownAccountNames() {
        let k = KnownAccount(id: "x", server: "https://vault.example.com:8443", username: "alice")
        XCTAssertEqual(k.name, "alice@vault.example.com:8443")
    }

    /// Outside the US storefront People says nothing about buying, and neither a seat change nor an invite can charge the
    /// card.
    func testTeamPayGate() {
        XCTAssertEqual(outsideLink("https://checkout.stripe.com/c/x", linkOut: true)?.host(), "checkout.stripe.com")
        XCTAssertNil(outsideLink("https://checkout.stripe.com/c/x", linkOut: false))
        XCTAssertNil(outsideLink("http://checkout.stripe.com/c/x", linkOut: true))
        XCTAssertNil(outsideLink(nil, linkOut: true))
        func team(paid: Bool, bought: Bool) -> TeamInfo {
            TeamInfo(id: "1", name: "Home", owner: "alice", isOwner: true, seats: 2, asked: 2, until: 1, paid: paid, bought: bought,
                     members: [], invited: [], checkout: nil, manage: nil)
        }
        XCTAssertFalse(offersSeats(team(paid: true, bought: true), linkOut: false))
        XCTAssertTrue(offersSeats(team(paid: true, bought: true), linkOut: true))
        XCTAssertTrue(offersSeats(team(paid: false, bought: true), linkOut: false))
        XCTAssertTrue(offersSeats(team(paid: true, bought: false), linkOut: false))
        XCTAssertTrue(givesSeat(.free, linkOut: false))
        XCTAssertTrue(givesSeat(.buy, linkOut: true))
        XCTAssertFalse(givesSeat(.buy, linkOut: false))
        for s in [Seat.full, .unpaid, .noTeam] { XCTAssertFalse(givesSeat(s, linkOut: true)) }
    }

    /// The sidebar's kinds (in the core's order) and tags (by name, whatever the case), each with how many.
    func testKindsAndTags() {
        func item(_ kind: String, _ tags: [String]) -> ItemSummary {
            ItemSummary(accountId: "a", vaultId: "v", vaultName: "", id: UUID().uuidString, kind: kind, title: "", subtitle: "", favorite: false, archived: false, trashed: 0, hasUsername: false, hasPassword: false, hasTotp: false, tags: tags, updated: 0, brand: "", iconHost: "")
        }
        let (kinds, tags) = AppModel.kindsAndTags([item("note", ["work"]), item("login", ["Home", "work"]), item("login", []), item("newer", ["b"])], order: itemKinds().map(\.id))
        XCTAssertEqual(kinds, [Count(name: "login", n: 2), Count(name: "note", n: 1), Count(name: "newer", n: 1)])
        XCTAssertEqual(tags, [Count(name: "b", n: 1), Count(name: "Home", n: 1), Count(name: "work", n: 2)])
    }

    /// The accounts folded in the sidebar, as `@AppStorage` keeps them.
    func testFoldedAccounts() {
        XCTAssertTrue(AccountIds(rawValue: "").ids.isEmpty)
        var folded = AccountIds()
        folded.ids = ["b2", "a1"]
        XCTAssertEqual(folded.rawValue, "a1 b2")
        XCTAssertEqual(AccountIds(rawValue: folded.rawValue), folded)
    }

    /// A click picks one item, ⌘-click several, and Recently Deleted one at a time (UI.md "Selecting many").
    func testListSelection() {
        func pick(_ s: Set<String>, selecting: Bool = false, trash: Bool = false, open: String? = nil) -> String {
            let (o, p) = AppModel.pick(s, selecting: selecting, oneAtATime: trash, open: open)
            return "\(o ?? "-") \(p.sorted())"
        }
        XCTAssertEqual(pick(["a"]), "a []")
        XCTAssertEqual(pick([]), "- []")
        XCTAssertEqual(pick(["a", "b"], open: "a"), "- [\"a\", \"b\"]")
        XCTAssertEqual(pick(["c"], selecting: true, open: "a"), "a [\"c\"]")
        XCTAssertEqual(pick(["a", "b"], trash: true, open: "a"), "b []")
        XCTAssertEqual(pick(["a", "b", "c"], trash: true, open: "a"), "a []")
    }

    @MainActor
    func testLockedAppHasNothing() {
        let dir = NSTemporaryDirectory() + UUID().uuidString
        defer { try? FileManager.default.removeItem(atPath: dir) }
        let app = PlaintextApp(dir: dir, device: "test")
        XCTAssertFalse(app.isUnlocked())
        XCTAssertTrue(app.items(account: nil, vault: nil, query: "", archived: false).isEmpty)
        XCTAssertThrowsError(try app.sync(account: "nobody"))
    }
}

#if os(macOS)
import AppKit
import SwiftUI

/// A double-click in a revealed password selects all of it, so Copy takes it whole (#1216).
final class RevealedPasswordTests: XCTestCase {
    @MainActor
    func testDoubleClickCopiesTheWholePassword() throws {
        guard #available(macOS 15, *) else { throw XCTSkip("macOS 14 has no selection binding: word selection stays") }
        // The test copies to the real clipboard: put back whatever was on it.
        let saved: [NSPasteboardItem] = NSPasteboard.general.pasteboardItems?.map { item in
            let copy = NSPasteboardItem()
            for type in item.types { if let data = item.data(forType: type) { copy.setData(data, forType: type) } }
            return copy
        } ?? []
        defer { NSPasteboard.general.clearContents(); NSPasteboard.general.writeObjects(saved) }
        for password in ["ab-cd!ef-gh#ij", "pä-ss!wörd-ü"] {
            let box = Box()
            box.text = password
            let window = NSWindow(contentRect: NSRect(x: -10000, y: -10000, width: 420, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSHostingView(rootView: Host(box: box))
            window.orderFrontRegardless()
            defer { window.close() }
            spin()
            let field = try XCTUnwrap(textField(in: window.contentView!))
            XCTAssertTrue(window.makeFirstResponder(field))
            let editor = try XCTUnwrap(field.currentEditor() as? NSTextView)
            // What a double-click on "ab" does: a word selection, which stops at the hyphen.
            let word = editor.selectionRange(forProposedRange: NSRange(location: 1, length: 0), granularity: .selectByWord)
            XCTAssertEqual(word, NSRange(location: 0, length: 2))
            editor.setSelectedRange(word, affinity: .downstream, stillSelecting: true)
            editor.setSelectedRange(word, affinity: .downstream, stillSelecting: false)
            spin()
            XCTAssertEqual(editor.selectedRange(), NSRange(location: 0, length: (password as NSString).length), password)
            NSPasteboard.general.clearContents()
            editor.copy(nil)
            XCTAssertEqual(NSPasteboard.general.string(forType: .string), password)
            // A new password under the old selection doesn't crash.
            box.text = "x"
            spin()
            XCTAssertEqual(field.stringValue, "x")
        }
    }

    @Observable final class Box { var text = "" }

    struct Host: View {
        @Bindable var box: Box
        var body: some View { RevealedPassword(title: "Password", text: $box.text).padding() }
    }

    private func spin() { RunLoop.main.run(until: Date().addingTimeInterval(0.3)) }

    private func textField(in view: NSView) -> NSTextField? {
        if let f = view as? NSTextField, f.isEditable { return f }
        return view.subviews.lazy.compactMap { self.textField(in: $0) }.first
    }
}
#endif

#if os(macOS)
/// Quick Access's keys and what Auto-Type types (QuickAccess.swift).
final class QuickAccessTests: XCTestCase {
    private func item(user: Bool = true, password: Bool = true, code: Bool = false) -> ItemSummary {
        ItemSummary(accountId: "a", vaultId: "v", vaultName: "", id: "i", kind: "login", title: "GitHub", subtitle: "", favorite: false, archived: false, trashed: 0,
                    hasUsername: user, hasPassword: password, hasTotp: code, tags: [], updated: 0, brand: "", iconHost: "")
    }

    func testKeys() {
        let login = item(code: true), codeOnly = item(user: false, password: false, code: true)
        XCTAssertEqual(QuickAccess.action(for: .return, [], true, login), .type(code: false))
        XCTAssertEqual(QuickAccess.action(for: .return, [.command], true, login), .type(code: true))
        XCTAssertEqual(QuickAccess.action(for: .return, [], true, codeOnly), .type(code: true))
        // Over Plaintext itself there's nothing to type into.
        XCTAssertEqual(QuickAccess.action(for: .return, [], false, login), .copy("password"))
        XCTAssertEqual(QuickAccess.action(for: .return, [.command], false, login), nil)
        XCTAssertEqual(QuickAccess.action(for: .return, [], false, codeOnly), .openItem)
        XCTAssertEqual(QuickAccess.action(for: .c, [.command], true, login), .copy("password"))
        XCTAssertEqual(QuickAccess.action(for: .c, [.command, .shift], true, login), .copy("username"))
        XCTAssertEqual(QuickAccess.action(for: .c, [.command, .option], true, login), .copy("totp"))
        XCTAssertEqual(QuickAccess.action(for: .c, [.command, .option], true, item()), nil)
        XCTAssertEqual(QuickAccess.action(for: .o, [.command], true, login), .openItem)
        XCTAssertEqual(QuickAccess.action(for: .c, [], true, login), nil)
    }

    func testStrokes() {
        XCTAssertEqual(AutoType.strokes("al", "p\tä"), [.text("a"), .text("l"), .tab, .text("p"), .tab, .text("ä")])
        XCTAssertEqual(AutoType.strokes("", "pw"), [.text("p"), .text("w")])
        XCTAssertEqual(AutoType.strokes("u", ""), [.text("u")])
        // A Windows line break presses Return once; an emoji goes whole.
        XCTAssertEqual(AutoType.strokes("a\r\nb", "👍🏽"), [.text("a"), .enter, .text("b"), .tab, .text("👍🏽")])
    }
}
#endif
