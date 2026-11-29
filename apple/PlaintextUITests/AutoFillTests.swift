import XCTest

/// AutoFill and passkeys in Safari on the simulator, run by apple/autofill.sh:
/// it starts a local server with alice and her login for a local page
/// (PT_SERVER, PT_SECRET_KEY, PT_PASSWORD, PT_SITE) and answers every Face ID
/// prompt with a match.
final class AutoFillTests: XCTestCase {
    let app = XCUIApplication()
    let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    var env: [String: String] { ProcessInfo.processInfo.environment }
    var n = 0

    override func setUp() {
        continueAfterFailure = false
    }

    func shot(_ name: String) {
        n += 1
        sleep(1)
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        a.name = String(format: "%02d-%@", n, name)
        a.lifetime = .keepAlways
        add(a)
    }

    func wait(_ e: XCUIElement, _ timeout: TimeInterval = 20) -> XCUIElement {
        if !e.waitForExistence(timeout: timeout) { shot("missing") }
        XCTAssertTrue(e.exists, "missing \(e)")
        return e
    }

    /// Signs alice in, turns on Face ID and AutoFill.
    func signIn(onlyPlaintext: Bool = false) throws {
        app.launch()
        wait(app.buttons["Sign in"]).tap()
        wait(app.textFields["vault.example.com"]).tap()
        app.typeText(try XCTUnwrap(env["PT_SERVER"]))
        wait(app.buttons["Continue"]).tap()
        if !app.textFields["alex"].waitForExistence(timeout: 10) { app.buttons["Continue"].tap() }
        wait(app.textFields["alex"]).tap()
        app.typeText("alice")
        wait(app.buttons["Enter Secret Key"]).tap()
        wait(app.textViews.firstMatch.exists ? app.textViews.firstMatch : app.textFields.firstMatch).tap()
        app.typeText(try XCTUnwrap(env["PT_SECRET_KEY"]))
        wait(app.buttons["Continue"]).tap()
        let pw = wait(app.secureTextFields["Password"])
        pw.tap()
        UIPasteboard.general.string = try XCTUnwrap(env["PT_PASSWORD"])
        pw.doubleTap()
        if app.menuItems["Paste"].waitForExistence(timeout: 3) { app.menuItems["Paste"].tap() } else { pw.typeText(env["PT_PASSWORD"]!) }
        app.typeText("\n")
        let turnOn = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Turn on'")).firstMatch
        wait(turnOn, 60).tap()
        wait(app.tabBars.buttons["Settings"], 30).tap()
        let use = app.buttons["Use Plaintext for AutoFill"]
        for _ in 0..<4 where !use.isHittable { app.swipeUp() }
        use.tap()
        shot("turn-on-autofill")
        // The system's question.
        let allow = springboard.buttons.matching(NSPredicate(format: "label IN {'Allow', 'Turn On', 'Use'}")).firstMatch
        if allow.waitForExistence(timeout: 10) { allow.tap() }
        if !app.staticTexts["On"].waitForExistence(timeout: 5) {
            // The simulator has no service behind that prompt: Settings → General → AutoFill & Passwords.
            let settings = XCUIApplication(bundleIdentifier: "com.apple.Preferences")
            settings.launch()
            for label in ["General", "AutoFill & Passwords"] {
                let row = settings.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
                for _ in 0..<5 where !(row.exists && row.isHittable) { settings.swipeUp() }
                wait(row).tap()
            }
            shot("settings-autofill")
            // "AutoFill from": Passwords, then Plaintext.
            let label = wait(settings.staticTexts["Plaintext"])
            // Its switch sits at the right edge of the row (it has no label of its own).
            let window = settings.windows.firstMatch.frame
            // Sets the switch of the row `row` names (it keeps its state across reinstalls).
            let toggle = { (row: XCUIElement, on: Bool) in
                let sw = settings.switches.allElementsBoundByIndex.first { abs($0.frame.midY - row.frame.midY) < 30 }
                if (sw?.value as? String == "1") != on {
                    settings.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: window.maxX - 50, dy: row.frame.midY + 8)).tap()
                }
            }
            toggle(label, true)
            sleep(2)
            // Only Plaintext, so the passkey sheets go to it (Apple's Passwords app is the default otherwise).
            if onlyPlaintext {
                // The "Passwords" row just above Plaintext's.
                let row = settings.staticTexts.matching(NSPredicate(format: "label == 'Passwords'")).allElementsBoundByIndex
                    .first { $0.frame.midY < label.frame.midY && $0.frame.midY > label.frame.midY - 120 }
                toggle(try XCTUnwrap(row), false)
                sleep(2)
                let turnOff = settings.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Turn Off'")).firstMatch
                if turnOff.waitForExistence(timeout: 3) { turnOff.tap() }
            }
            shot("settings-plaintext-on")
            app.activate()
            app.tabBars.buttons["Items"].tap()
            app.tabBars.buttons["Settings"].tap()
        }
        _ = app.staticTexts["On"].waitForExistence(timeout: 10)
        shot("autofill-on")
    }

    /// An element in whichever process draws it: Safari, the system's sheets, or our extension.
    func find(_ format: String, _ args: CVarArg..., timeout: TimeInterval = 8) -> XCUIElement? {
        let p = NSPredicate(format: format, argumentArray: args)
        let apps = [safari, springboard, XCUIApplication(bundleIdentifier: "com.borodutch.plaintext.autofill"), XCUIApplication(bundleIdentifier: "com.apple.AuthKitUIService")]
        let end = Date().addingTimeInterval(timeout)
        repeat {
            for a in apps {
                let e = a.descendants(matching: .any).matching(p).firstMatch
                if e.exists { return e }
            }
            usleep(300_000)
        } while Date() < end
        return nil
    }

    /// What every process shows, for working out a system sheet's buttons.
    func dump() {
        for a in [safari, springboard, XCUIApplication(bundleIdentifier: "com.borodutch.plaintext.autofill")] {
            let t = XCTAttachment(string: a.debugDescription)
            t.name = "tree-\(n)"
            t.lifetime = .keepAlways
            add(t)
        }
    }

    func openInSafari(_ url: String) {
        safari.launch()
        let address = safari.textFields.matching(NSPredicate(format: "identifier CONTAINS 'URL' OR label CONTAINS 'Address'")).firstMatch
        if !address.waitForExistence(timeout: 5) { safari.buttons.matching(NSPredicate(format: "label CONTAINS 'Address'")).firstMatch.tap() }
        address.tap()
        safari.typeText(url + "\n")
    }

    func testFillsALoginInSafari() throws {
        try signIn()
        openInSafari(try XCTUnwrap(env["PT_SITE"]))
        let pw = wait(safari.webViews.secureTextFields.firstMatch, 30)
        pw.tap()
        shot("keyboard")
        // The QuickType bar offers alice's login, named by the identity store.
        let suggestion = safari.buttons.matching(NSPredicate(format: "label CONTAINS 'alice'")).firstMatch
        if suggestion.waitForExistence(timeout: 10) {
            suggestion.tap()
        } else {
            // Or the passwords button opens the list.
            safari.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'password'")).firstMatch.tap()
            shot("passwords-menu")
            // Which provider: the picker's button, not the status bar's way back to the app.
            let end = Date().addingTimeInterval(6)
            pick: while Date() < end {
                for a in [safari, springboard] {
                    if let b = a.buttons.matching(NSPredicate(format: "label == 'Plaintext'")).allElementsBoundByIndex.first(where: { $0.frame.minY > 100 }) {
                        b.tap()
                        break pick
                    }
                }
                usleep(300_000)
            }
        }
        shot("after-pick")
        // Face ID matches (the script), then the sheet fills; a list asks to pick.
        if let row = find("label BEGINSWITH 'Fill Local site'") { shot("sheet"); row.tap() }
        sleep(2)
        shot("filled")
        safari.webViews.buttons["Sign in"].tap()
        XCTAssertTrue(safari.webViews.staticTexts["Signed in as alice@example.com with the right password"].waitForExistence(timeout: 15))
        shot("signed-in")
    }

    /// Tap whatever the system's passkey sheets ask, until `done` shows.
    func through(_ done: XCUIElement, labels: [String]) {
        let end = Date().addingTimeInterval(60)
        while Date() < end, !done.exists {
            for l in labels {
                if let b = find("label == %@ AND elementType == %d", l, XCUIElement.ElementType.button.rawValue, timeout: 0.5), b.isHittable { b.tap(); shot("tap-\(l)"); dump() }
            }
        }
    }

    func testPasskeyInSafari() throws {
        try signIn(onlyPlaintext: true)
        openInSafari(try XCTUnwrap(env["PT_SITE"]) + "passkey.html")
        wait(safari.webViews.buttons["Register"], 30).tap()
        sleep(3)
        shot("register-sheet")
        dump()
        let registered = safari.webViews.staticTexts["Registered a passkey"]
        through(registered, labels: ["Add Passkey", "Try again", "Save passkey"])
        XCTAssertTrue(registered.exists)
        shot("registered")
        safari.webViews.buttons["Sign in"].tap()
        sleep(3)
        shot("sign-in-sheet")
        dump()
        let signedIn = safari.webViews.staticTexts["Signed in with a passkey: signature verified"]
        // Offered straight away when the system knows the passkey; else through "More from Plaintext…".
        if let more = find("label == %@", "More from Plaintext…", timeout: 3) {
            more.tap()
            find("label == %@", "Continue", timeout: 3)?.tap()
            shot("more-from-plaintext")
        }
        through(signedIn, labels: ["Use Passkey", "Try again", "Sign in with the passkey for alice@example.com"])
        XCTAssertTrue(signedIn.exists)
        shot("signed-in")
    }
}
