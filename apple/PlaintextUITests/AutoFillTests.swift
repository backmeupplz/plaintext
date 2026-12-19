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
        // The tests find controls by their English labels, whatever the simulator's language.
        app.launchArguments = ["-AppleLanguages", "(en)"]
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

    /// Signs alice in, turns on Face ID and (with `autoFill`) AutoFill.
    func signIn(onlyPlaintext: Bool = false, autoFill: Bool = true) throws {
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
        // Face ID, Touch ID (an iPhone Duo, an iPad with a top button) or the passcode (a simulator without either).
        wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Turn on '")).firstMatch, 60).tap()
        guard autoFill else { _ = wait(app.buttons["New item"], 30); return } // on iPhone and iPad alike (iPad has no tab bar)
        wait(app.tabBars.buttons["Settings"], 30).tap()
        let use = app.buttons["Use Plaintext for AutoFill"]
        for _ in 0..<4 where !use.isHittable { app.swipeUp() }
        // No button when AutoFill is already on from an earlier run on this simulator.
        if use.exists { use.tap() }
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

    /// A double tap in a revealed password and the menu's Copy take the whole
    /// password, not the run between two symbols (#1216), in Create your
    /// account, the item editor and Change password.
    func testCopyTakesTheWholeRevealedPassword() throws {
        // The runner can't read the app's pasteboard: clear the field and paste back into it.
        // The item editor's field already holds a generated password.
        func copyChecks(_ field: XCUIElement, _ name: String) throws {
            field.tap()
            field.typeText("ab-cd!ef-gh#ij")
            let password = try XCTUnwrap(field.value as? String)
            field.doubleTap()
            shot("\(name)-selected")
            wait(app.menuItems["Copy"], 5).tap()
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: password.count))
            field.doubleTap()
            wait(app.menuItems["Paste"], 5).tap()
            XCTAssertEqual(field.value as? String, password, name)
        }
        app.launch()
        wait(app.buttons["Create account"]).tap()
        wait(app.textFields["vault.example.com"]).tap()
        app.typeText(try XCTUnwrap(env["PT_SERVER"]))
        wait(app.buttons["Continue"]).tap()
        wait(app.buttons["Show password"]).tap()
        try copyChecks(wait(app.textFields["A long, memorable password"]), "create-account")
        app.terminate()

        try signIn(autoFill: false)
        wait(app.buttons["New item"]).tap()
        wait(app.staticTexts["Login"]).tap()
        try copyChecks(wait(app.textFields["Password"]), "item-editor")
        app.buttons["Cancel"].tap()
        wait(app.buttons["Discard changes"]).tap()

        wait(app.tabBars.buttons["Settings"]).tap()
        wait(app.staticTexts["alice"]).tap()
        let change = app.buttons["Change password"]
        for _ in 0..<6 where !change.isHittable { app.swipeUp() }
        change.tap()
        wait(app.buttons["Show password"]).tap()
        try copyChecks(wait(app.textFields["New password"]), "change-password")
    }

    /// Screenshots of the password generator's button in Create your account
    /// and the item editor, and the sheet it opens (#1242).
    func testGeneratorScreens() throws {
        let generate = app.buttons["Generate a password"]
        app.launch()
        wait(app.buttons["Create account"]).tap()
        wait(app.textFields["vault.example.com"]).tap()
        app.typeText(try XCTUnwrap(env["PT_SERVER"]))
        wait(app.buttons["Continue"]).tap()
        _ = wait(app.secureTextFields["A long, memorable password"])
        shot("create-account")
        wait(generate).tap()
        shot("create-account-generator")
        wait(app.buttons["Use"]).tap()
        shot("create-account-generated")
        app.terminate()

        try signIn(autoFill: false)
        wait(app.buttons["New item"]).tap()
        wait(app.staticTexts["Login"]).tap()
        _ = wait(generate)
        shot("item-editor")
        generate.tap()
        _ = wait(app.buttons["Use"])
        shot("item-editor-generator")
    }

    /// Send feedback (FEEDBACK=1), on iPhone and iPad: from first run and the item list's toolbar (and the iPad's sidebar).
    /// The simulator has no Mail, so each ends in the toast saying the address and details were copied.
    func testFeedback() throws {
        let copied = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'No mail app opened'")).firstMatch
        app.launch()
        shot("feedback-welcome")
        wait(app.buttons["Send feedback"]).tap()
        _ = wait(copied, 10)
        shot("feedback-welcome-copied")
        app.terminate()

        try signIn(autoFill: false)
        _ = wait(app.staticTexts["Local site"], 30)
        shot("feedback-items")
        wait(app.buttons["Feedback"]).tap()
        _ = wait(copied, 10)
        shot("feedback-items-copied")
        if app.buttons["Send Feedback"].exists { // the iPad's sidebar
            // The first toast must go first, or it would pass for the sidebar's.
            let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: copied)
            XCTAssertEqual(XCTWaiter.wait(for: [gone], timeout: 10), .completed)
            app.buttons["Send Feedback"].tap()
            _ = wait(copied, 10)
            shot("feedback-sidebar-copied")
        }
    }

    /// App Store screenshots (STORE=1), on iPhone and iPad: the items, one login,
    /// Watchtower, and alice's plan with the App Store's Subscribe rows.
    func testStoreScreens() throws {
        try signIn(autoFill: false)
        if let langs = env["PT_LANGS"] { return try storeScreens(langs.split(separator: " ").map(String.init)) }
        let first = wait(app.staticTexts["GitHub"], 30)
        sleep(2)
        shot("store-items")
        first.tap()
        _ = wait(app.staticTexts["octo.alice"])
        shot("store-item")
        // The phone's tabs (on an iPhone Duo's cover display a rail, which isn't a tab bar to XCUITest), or the sidebar.
        let tabs = app.buttons["Items"].exists
        if tabs { app.buttons["Watchtower"].firstMatch.tap() } else { wait(app.staticTexts["Watchtower"]).tap() }
        sleep(2)
        shot("store-watchtower")
        if env["PT_HINGE"] != nil {
            // An iPhone Duo's inner display, which autofill.sh keeps at each unfold (inner-1, inner-2): Watchtower
            // beside the item, then the item beside the list.
            fold(true)
            fold(false)
            app.buttons["Items"].tap()
            fold(true)
            fold(false)
        }
        if tabs { app.buttons["Settings"].firstMatch.tap() } else { wait(app.buttons["Settings"].firstMatch).tap() }
        wait(app.staticTexts["alice"]).tap()
        let restore = app.buttons["Restore Purchases"]
        for _ in 0..<4 where !(restore.exists && restore.isHittable) { app.swipeUp() }
        sleep(3)
        shot("store-plan")
    }

    /// The store screenshots in other languages (STORE_LANGS), after signing in in English: for each, autofill.sh
    /// gives the demo items that language's names (the test writes it to PT_RELABEL and waits for the file to go),
    /// then the app opens in it for the items, an item and Watchtower, and on an iPhone Duo its inner display.
    /// PT_LABELS has each language's names for the tabs and the Wi-Fi item.
    func storeScreens(_ langs: [String]) throws {
        let labels = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(try XCTUnwrap(env["PT_LABELS"]).utf8)) as? [String: [String: String]])
        let relabel = try XCTUnwrap(env["PT_RELABEL"])
        for lang in langs {
            let l = try XCTUnwrap(labels[lang], lang)
            app.terminate()
            try lang.write(toFile: relabel, atomically: true, encoding: .utf8)
            for _ in 0..<60 where FileManager.default.fileExists(atPath: relabel) { sleep(1) }
            XCTAssertFalse(FileManager.default.fileExists(atPath: relabel), "the demo items didn't get their \(lang) names")
            app.launchArguments = ["-AppleLanguages", "(\(lang))"]
            app.launch()
            let first = wait(app.staticTexts["GitHub"], 60)
            _ = app.staticTexts[l["wifi"]!].waitForExistence(timeout: 10) // the renamed items, once synced
            sleep(2)
            shot("\(lang)-store-items")
            first.tap()
            _ = wait(app.staticTexts["octo.alice"])
            shot("\(lang)-store-item")
            let tabs = app.buttons[l["Items"]!].exists
            if tabs { app.buttons[l["Watchtower"]!].firstMatch.tap() } else { wait(app.staticTexts[l["Watchtower"]!]).tap() }
            sleep(2)
            shot("\(lang)-store-watchtower")
            if env["PT_HINGE"] != nil {
                fold(true)
                fold(false)
                app.buttons[l["Items"]!].tap()
                fold(true)
                fold(false)
            }
        }
    }

    /// One language's screens (SHOT_LANG=<code> with STORE=1, for the layout with long or right-to-left text):
    /// first run, then after a relaunch in that language the items, an item, Watchtower and Settings. Sign-in goes
    /// in English; the rest goes by position and by the items' titles, which aren't translated.
    func testLanguageScreens() throws {
        let lang = ["-AppleLanguages", "(\(try XCTUnwrap(env["PT_LANG"])))"]
        app.launchArguments = lang
        app.launch()
        sleep(3)
        shot("welcome")
        app.terminate()
        app.launchArguments = ["-AppleLanguages", "(en)"]
        try signIn(autoFill: false)
        app.terminate()
        app.launchArguments = lang
        app.launch()
        let first = wait(app.staticTexts["GitHub"], 60)
        sleep(2)
        shot("items")
        first.tap()
        _ = wait(app.staticTexts["octo.alice"])
        shot("item")
        let tabs = app.tabBars.buttons
        if tabs.count > 0 { tabs.element(boundBy: 1).tap() } else { wait(app.staticTexts["Watchtower"]).tap() }
        sleep(2)
        shot("watchtower")
        if tabs.count > 0 { tabs.element(boundBy: tabs.count - 1).tap() } else { wait(app.buttons["settings"]).tap() }
        sleep(2)
        shot("settings")
        app.swipeUp()
        app.swipeUp()
        shot("settings-more")
        app.swipeDown()
        app.swipeDown()
        wait(app.staticTexts["alice"]).tap()
        sleep(2)
        shot("account")
    }

    /// Settings → Language (LANG_PICK=1): choosing Deutsch makes the app speak German once it opens again, with no
    /// launch argument, and choosing the device's language again goes back.
    func testLanguagePicker() throws {
        try signIn(autoFill: false)
        wait(app.tabBars.buttons["Settings"], 30).tap()
        // A menu picker's label carries its value ("Language, Same as this device").
        let picker = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Language'")).firstMatch
        for _ in 0..<8 where !picker.exists { app.swipeUp() }
        if !picker.isHittable { app.swipeDown() }
        wait(picker).tap()
        wait(app.buttons["Deutsch"]).tap()
        _ = wait(app.staticTexts["Plaintext speaks it the next time it opens."])
        shot("picked")
        app.terminate()
        app.launchArguments = []
        app.launch()
        let settings = wait(app.tabBars.buttons["Einstellungen"], 60)
        shot("german")
        settings.tap()
        let sprache = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Sprache'")).firstMatch
        for _ in 0..<8 where !sprache.exists { app.swipeUp() }
        if !sprache.isHittable { app.swipeDown() }
        wait(sprache).tap()
        wait(app.buttons["Wie dieses Gerät"]).tap()
        app.terminate()
        app.launch()
        _ = wait(app.tabBars.buttons["Settings"], 60)
        shot("english-again")
    }

    /// Folds or unfolds an iPhone Duo. With PT_HINGE, autofill.sh turns the simulator's hinge: the test writes "flat"
    /// or "closed" there and the script takes the file away once done. Without it, on any iPhone, the app
    /// (-foldOnTurn, Debug) takes turning it sideways for unfolding.
    func fold(_ open: Bool) {
        if let hinge = env["PT_HINGE"] {
            try? (open ? "flat" : "closed").write(toFile: hinge, atomically: true, encoding: .utf8)
            for _ in 0..<30 where FileManager.default.fileExists(atPath: hinge) { sleep(1) }
            sleep(3)
        } else {
            XCUIDevice.shared.orientation = open ? .landscapeLeft : .portrait
            sleep(2)
        }
    }

    /// iPhone Duo (FOLD=1): folding switches between the tabs and the sidebar with columns while the app runs, and keeps
    /// the open item, the editor with what's typed in it, and Watchtower (`fold` says how it folds).
    func testFoldKeepsThePlace() throws {
        if env["PT_HINGE"] == nil {
            app.launchArguments += ["-foldOnTurn"]
            XCUIDevice.shared.orientation = .portrait
            addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        }
        // The phone's tabs (on the Duo's cover display a rail at the side, which isn't a tab bar to XCUITest).
        let tabs = app.buttons["Items"]
        try signIn(autoFill: false)
        wait(app.staticTexts["Local site"], 30).tap()
        _ = wait(app.staticTexts["alice@example.com"])
        XCTAssertTrue(tabs.exists, "folded: the tabs")
        shot("folded-item")

        fold(true)
        shot("unfolded-item")
        XCTAssertFalse(tabs.exists, "unfolded: the columns, not the tabs")
        XCTAssertTrue(app.staticTexts["alice@example.com"].exists, "unfolding closed the item")

        // In a narrow window the sidebar may open over the columns, and the first tap outside it only closes it.
        wait(app.buttons["Edit"]).tap()
        if !app.textFields["Username"].waitForExistence(timeout: 3) { app.buttons["Edit"].tap() }
        let username = wait(app.textFields["Username"])
        username.tap()
        username.typeText(".folded")
        fold(false)
        XCTAssertTrue(tabs.exists, "folded again: the tabs")
        XCTAssertEqual(username.value as? String, "alice@example.com.folded", "folding dropped the editor or what was typed")
        shot("folded-editor")
        wait(app.buttons["Cancel"]).tap()
        wait(app.buttons["Discard changes"]).tap()
        XCTAssertTrue(wait(app.staticTexts["alice@example.com"]).exists, "folding closed the item behind the editor")

        wait(app.buttons["Watchtower"]).tap()
        _ = wait(app.staticTexts["Reused"])
        fold(true)
        XCTAssertFalse(tabs.exists, "unfolded: the columns")
        XCTAssertTrue(wait(app.staticTexts["Reused"], 5).exists, "unfolding left Watchtower")
        shot("unfolded-watchtower")
        fold(false)
        XCTAssertTrue(wait(app.staticTexts["Reused"]).exists, "folding left Watchtower")
        XCTAssertTrue(app.buttons["Watchtower"].isSelected, "folding left Watchtower")

        // An item opened from Watchtower stays open too.
        wait(app.staticTexts["Local site"].firstMatch).tap()
        _ = wait(app.staticTexts["alice@example.com"])
        fold(true)
        XCTAssertTrue(wait(app.staticTexts["alice@example.com"], 5).exists, "unfolding closed the item opened from Watchtower")
        shot("unfolded-watchtower-item")
        fold(false)
    }

    /// Face ID right after sign-in, and again once the app starts afresh: the lock
    /// screen asks by itself, and the matcher's answer opens the vaults with no password.
    func testFaceIDAfterRelaunch() throws {
        try signIn(autoFill: false)
        app.terminate()
        app.launch()
        wait(app.tabBars.buttons["Settings"], 30)
        shot("unlocked-with-face-id")
    }

    /// Settings → alice → Delete account, on iPhone and iPad: a wrong password is
    /// refused in the sheet, the right one deletes her, and the app is back at first run.
    func testDeleteAccount() throws {
        try signIn(autoFill: false)
        let tab = app.tabBars.buttons["Settings"]
        if tab.exists { tab.tap() } else { wait(app.buttons["Settings"].firstMatch).tap() } // iPad: the sidebar's gear
        wait(app.staticTexts["alice"]).tap()
        let delete = app.buttons["Delete account"]
        for _ in 0..<6 where !(delete.exists && delete.isHittable) { app.swipeUp() }
        shot("account")
        wait(delete).tap()
        let pw = wait(app.secureTextFields["Password"])
        shot("delete-account")
        pw.tap()
        pw.typeText("wrong")
        wait(app.buttons["Delete"]).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'That password didn'")).firstMatch, 60)
        shot("wrong-password")
        pw.tap()
        pw.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 5))
        UIPasteboard.general.string = try XCTUnwrap(env["PT_PASSWORD"])
        pw.doubleTap()
        if app.menuItems["Paste"].waitForExistence(timeout: 3) { app.menuItems["Paste"].tap() } else { pw.typeText(env["PT_PASSWORD"]!) }
        app.buttons["Delete"].tap()
        // Her only account: the app is back where it started.
        _ = wait(app.buttons["Create account"], 60)
        shot("deleted")
    }

    /// Settings → alice → Add a device → Scan a code on the new device, with the code `plaintext signin --qr` shows
    /// (PT_PAIR, pasted: the simulator has no camera). The phone names the device, and once confirmed the CLI gets
    /// alice's Secret Key and signs in with her password (apple/autofill.sh checks that).
    func testScanANewDevicesCode() throws {
        try signIn(autoFill: false)
        let tab = app.tabBars.buttons["Settings"]
        if tab.exists { tab.tap() } else { wait(app.buttons["Settings"].firstMatch).tap() } // iPad: the sidebar's gear
        wait(app.staticTexts["alice"]).tap()
        let add = app.buttons["Add a device"]
        for _ in 0..<6 where !(add.exists && add.isHittable) { app.swipeUp() }
        wait(add).tap()
        shot("add-a-device")
        wait(app.buttons["Scan a code on the new device"]).tap()
        let field = wait(app.textFields["plaintext:…"])
        field.tap()
        UIPasteboard.general.string = try XCTUnwrap(env["PT_PAIR"])
        field.doubleTap()
        if app.menuItems["Paste"].waitForExistence(timeout: 3) { app.menuItems["Paste"].tap() } else { field.typeText(env["PT_PAIR"]!) }
        wait(app.buttons["Use this code"]).tap()
        let sign = wait(app.alerts.buttons["Sign it in"], 30)
        XCTAssertTrue(app.alerts.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Sign in CLI on '")).firstMatch.exists)
        shot("who-asks")
        sign.tap()
        // After Face ID the sheet closes, so the toast isn't hidden under it.
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label ENDSWITH 'type your password there'")).firstMatch, 30)
        let scan = app.buttons["Scan a code on the new device"]
        for _ in 0..<10 where scan.exists { sleep(1) }
        XCTAssertFalse(scan.exists)
        shot("answered")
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

    /// Passwords → More… → Export Data to Another App → everything → Plaintext,
    /// which then opens with the items waiting.
    func exportFromPasswords(_ tag: String) {
        let pw = XCUIApplication(bundleIdentifier: "com.apple.Passwords")
        pw.activate()
        wait(pw.buttons["More…"]).tap()
        wait(pw.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'Export'")).firstMatch).tap()
        wait(pw.buttons["Select All"]).tap()
        wait(pw.buttons["Continue"]).tap()
        // The system's sheets (drawn by springboard): an intro, the apps that can take them, then a confirmation.
        let plaintext = springboard.descendants(matching: .any).matching(NSPredicate(format: "label == 'Plaintext'"))
        for _ in 0..<3 where !(plaintext.firstMatch.exists && plaintext.firstMatch.isHittable) {
            let next = springboard.buttons["Continue"]
            if next.waitForExistence(timeout: 5) { next.tap() }
            sleep(2)
        }
        shot("\(tag)-apps")
        wait(plaintext.firstMatch).tap()
        wait(springboard.buttons["Continue"]).tap()
        wait(springboard.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Continue in'")).firstMatch).tap()
    }

    /// Plaintext is listed in Passwords' Export Data to Another App (iOS 26+) and takes
    /// a login from it. An editor without changes makes way for the import; one with
    /// changes stays, and the import shows after Cancel.
    func testCredentialExchangeFromPasswords() throws {
        try signIn()
        let pw = XCUIApplication(bundleIdentifier: "com.apple.Passwords")
        pw.launch()
        if pw.buttons["Continue"].waitForExistence(timeout: 6) { pw.buttons["Continue"].tap() }
        if springboard.buttons["Don’t Allow"].waitForExistence(timeout: 6) { springboard.buttons["Don’t Allow"].tap() }
        // A login to export (kept from an earlier run).
        if wait(pw.buttons["AllTile"]).label.contains(" 0 ") {
            wait(pw.buttons["NewPasswordButton"]).tap()
            sleep(2)
            for (f, text) in zip(pw.textFields.allElementsBoundByIndex + pw.secureTextFields.allElementsBoundByIndex, ["example.com", "bob@example.com", "hunter2-hunter2"]) {
                f.tap()
                pw.typeText(text)
            }
            wait(pw.buttons.matching(NSPredicate(format: "label IN {'Save', 'Done'}")).firstMatch).tap()
            sleep(2)
        }

        app.activate()
        wait(app.tabBars.buttons["Items"]).tap()
        wait(app.buttons["New item"]).tap()
        wait(app.buttons["Login"]).tap()
        _ = wait(app.textFields["Title"])
        exportFromPasswords("clean")
        wait(app.buttons["Import"]).tap()
        sleep(3)
        shot("imported")

        wait(app.tabBars.buttons["Items"]).tap()
        wait(app.buttons["New item"]).tap()
        wait(app.buttons["Login"]).tap()
        wait(app.textFields["Title"]).tap()
        app.typeText("Draft")
        exportFromPasswords("dirty")
        sleep(3)
        shot("dirty-editor-stays")
        XCTAssertTrue(app.textFields["Title"].exists)
        XCTAssertFalse(app.buttons["Import"].exists)
        app.buttons["Cancel"].tap()
        let discard = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Discard'")).firstMatch
        if discard.waitForExistence(timeout: 3) { discard.tap() }
        _ = wait(app.buttons["Import"])
        shot("import-after-cancel")
        app.buttons["Cancel"].tap()

        wait(app.tabBars.buttons["Items"]).tap()
        XCTAssertTrue(app.staticTexts["example.com"].waitForExistence(timeout: 10))
        shot("items")
    }
}
