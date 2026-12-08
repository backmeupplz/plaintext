import XCTest
@testable import Plaintext

/// The Swift side of the bridge: the shared formats and tools the screens rely on.
final class PlaintextTests: XCTestCase {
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
        XCTAssertTrue(itemTemplate(kind: "card").sections.flatMap(\.fields).contains { $0.kind == "card_number" })
        XCTAssertEqual(kindIcon("wifi"), "wifi")
        XCTAssertNotNil(totpCode(spec: "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"))
    }

    func testKnownAccountNames() {
        let k = KnownAccount(id: "x", server: "https://vault.example.com:8443", username: "alice")
        XCTAssertEqual(k.name, "alice@vault.example.com:8443")
    }

    /// Outside the US storefront the Team screen says nothing about buying, and a seat change can't charge the card.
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
    }

    @MainActor
    func testLockedAppHasNothing() {
        let app = PlaintextApp(dir: NSTemporaryDirectory() + UUID().uuidString, device: "test")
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
