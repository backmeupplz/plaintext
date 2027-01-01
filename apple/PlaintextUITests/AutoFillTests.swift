import CoreImage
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

    /// Taps a row of the iPad's sidebar, or what's over it. Where it's hidden (an 11-inch iPad in portrait) it's shown
    /// over the columns for that, then hidden again.
    func sidebar(_ row: String) { sidebar(tap: app.collectionViews["Sidebar"].staticTexts[row].firstMatch) }
    func sidebar(tap row: XCUIElement) {
        let show = app.buttons["Show Sidebar"].firstMatch
        let hidden = show.exists || env["PT_HINGE"] != nil // on a Duo it may lie over them already
        if show.exists { show.tap() }
        // A Duo's is short: down to the row, or back up.
        let side = app.collectionViews["Sidebar"]
        _ = row.waitForExistence(timeout: 2)
        for _ in 0..<3 where !(row.exists && row.isHittable) { side.swipeUp() }
        for _ in 0..<3 where !(row.exists && row.isHittable) { side.swipeDown() }
        wait(row).tap()
        guard hidden else { return }
        app.navigationBars["Plaintext"].buttons["Hide Sidebar"].tap()
        _ = app.buttons["Show Sidebar"].firstMatch.waitForExistence(timeout: 5)
    }

    /// Alice in Settings (on an iPad her heading in the sidebar says the same).
    var accountRow: XCUIElement { app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'alice, '")).firstMatch }

    /// Onboarding's server, username, Secret Key and password steps.
    func signInForm(_ name: String, _ key: String, _ password: String) throws {
        wait(app.textFields["vault.example.com"]).tap()
        app.typeText(try XCTUnwrap(env["PT_SERVER"]))
        wait(app.buttons["Continue"]).tap()
        if !app.textFields["alex"].waitForExistence(timeout: 10) { app.buttons["Continue"].tap() }
        wait(app.textFields["alex"]).tap()
        app.typeText(name)
        wait(app.buttons["Enter Secret Key"]).tap()
        wait(app.textViews.firstMatch.exists ? app.textViews.firstMatch : app.textFields.firstMatch).tap()
        app.typeText(key)
        wait(app.buttons["Continue"]).tap()
        let pw = wait(app.secureTextFields["Password"])
        pw.tap()
        UIPasteboard.general.string = password
        pw.doubleTap()
        if app.menuItems["Paste"].waitForExistence(timeout: 3) { app.menuItems["Paste"].tap() } else { pw.typeText(password) }
        app.typeText("\n")
    }

    /// Signs alice in, turns on Face ID and (with `autoFill`) AutoFill.
    func signIn(onlyPlaintext: Bool = false, autoFill: Bool = true) throws {
        app.launch()
        wait(app.buttons["Sign in"]).tap()
        try signInForm("alice", XCTUnwrap(env["PT_SECRET_KEY"]), XCTUnwrap(env["PT_PASSWORD"]))
        // Face ID, Touch ID (an iPhone Duo, an iPad with a top button) or the passcode (a simulator without either).
        wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Turn on '")).firstMatch, 60).tap()
        guard autoFill else { _ = wait(app.buttons["New item"], 30); return } // on iPhone and iPad alike (iPad has no tab bar)
        // The tab bar's, or on an iPad (no tab bar) the sidebar's gear.
        let settingsTab = app.tabBars.buttons["Settings"]
        _ = app.buttons["Settings"].waitForExistence(timeout: 30)
        (settingsTab.exists ? settingsTab : app.buttons["settings"]).tap()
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
            // Settings again, to show the new state (an iPad's stays open beside the list).
            if settingsTab.exists {
                app.tabBars.buttons["Items"].tap()
                settingsTab.tap()
            }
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
        wait(accountRow).tap()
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
        app.buttons["Use"].tap()

        // A new username, then the history of both: the password hidden until shown, and Clear history (#1828).
        wait(app.buttons["Generate a username"]).tap()
        let name = wait(app.staticTexts.matching(NSPredicate(format: "label MATCHES '[a-z]{6,18}[0-9]{2}'")).firstMatch).label
        shot("item-editor-username")
        app.buttons["Use"].tap()
        XCTAssertEqual(wait(app.textFields["Username"]).value as? String, name)
        app.buttons["Generate a username"].tap()
        wait(app.buttons["Generator history"]).tap()
        _ = wait(app.staticTexts[name])
        let history = wait(app.navigationBars["Generator history"])
        wait(app.buttons["Show password"].firstMatch).tap()
        shot("generator-history")
        app.buttons["Clear history"].tap()
        wait(app.buttons.matching(NSPredicate(format: "label == 'Clear history'")).element(boundBy: 1)).tap()
        _ = wait(app.staticTexts["Nothing here yet. What you copy or use from the generator shows up here."])
        XCTAssertFalse(app.staticTexts[name].exists)
        XCTAssertTrue(history.exists)
    }

    /// A vault's people (SHARE=1), on iPhone and iPad: *Share* over an empty vault's list, bob offered by name, his role
    /// changed where he's listed, then removed.
    func testSharesAVault() throws {
        try signIn(autoFill: false)
        let menu = app.buttons["Vault: All items"]
        if menu.waitForExistence(timeout: 5) {
            menu.tap()
            wait(app.buttons["Family"].firstMatch).tap()
        } else {
            sidebar("Family")
        }
        _ = wait(app.staticTexts["Can manage · 1 member"])
        shot("vault-bar")
        wait(app.buttons["Share"].firstMatch).tap()
        let bob = wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'bob'")).firstMatch)
        shot("add-someone")
        bob.tap()
        // His invite verified him: found, with what he gets still to choose.
        _ = wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Role'")).firstMatch)
        shot("found")
        wait(app.buttons.matching(NSPredicate(format: "label == 'Share'")).allElementsBoundByIndex.last ?? app.buttons["Share"]).tap()
        let access = wait(app.buttons["Access for bob"].firstMatch)
        XCTAssertEqual(access.value as? String, "Can edit")
        shot("shared")
        for role in ["Can view", "Can manage"] {
            access.tap()
            wait(app.buttons[role].firstMatch).tap()
            expectation(for: NSPredicate(format: "value == %@", role), evaluatedWith: access)
            waitForExpectations(timeout: 20)
        }
        shot("role-changed")
        access.tap()
        shot("role-menu")
        wait(app.buttons["Remove from vault"].firstMatch).tap()
        wait(app.buttons["Remove"].firstMatch).tap()
        XCTAssertTrue(access.waitForNonExistence(timeout: 20))
        // Offered again, since he's out.
        _ = wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'bob'")).firstMatch)
        shot("removed")
        app.buttons["Done"].tap()
        _ = wait(app.staticTexts["Can manage · 1 member"])
    }

    /// The People page (PEOPLE=1), on iPhone and iPad: alice makes a team, invites bob to it with a vault, sees that one
    /// more seat costs money (and doesn't buy it), shares a vault with carol, whom she hasn't verified, makes a link, and
    /// on bob's page changes his access, takes the invite and the vault back, disables him and enables him again. Then bob
    /// joins after all, she removes him from the team and its vault at once, and deletes his account.
    func testPeople() throws {
        func text(_ start: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", start)).firstMatch }
        func button(_ start: String) -> XCUIElement { app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", start)).firstMatch }
        func tap(_ e: XCUIElement) {
            for _ in 0..<5 where !(e.exists && e.isHittable) { app.swipeUp() }
            wait(e).tap()
        }
        func pay(_ what: String) throws {
            let file = try XCTUnwrap(env["PT_PAY"])
            try what.write(toFile: file, atomically: true, encoding: .utf8)
            for _ in 0..<20 where FileManager.default.fileExists(atPath: file) { sleep(1) }
            XCTAssertFalse(FileManager.default.fileExists(atPath: file), "not \(what)")
            // The page reads it when it's opened.
            app.navigationBars["People"].buttons.firstMatch.tap()
            tap(button("People"))
            _ = wait(app.navigationBars["People"])
        }
        func find(_ name: String) {
            wait(app.textFields["Their username"]).tap()
            app.typeText(name + "\n")
            _ = wait(app.staticTexts[name])
        }
        func pick(_ vault: String, _ role: String) {
            tap(button("Access to \(vault)"))
            wait(app.buttons[role].firstMatch).tap()
        }
        try signIn(autoFill: false)
        // An 11-inch iPad hides the sidebar, and its gear, in portrait.
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        if UIDevice.current.userInterfaceIdiom == .pad { XCUIDevice.shared.orientation = .landscapeLeft }
        let tab = app.tabBars.buttons["Settings"]
        if tab.exists { tab.tap() } else { wait(app.buttons["Settings"].firstMatch).tap() } // iPad: the sidebar's gear
        wait(accountRow).tap()
        tap(button("People"))
        _ = wait(button("bob"))
        XCTAssertTrue(button("carol").label.contains("Not verified yet"))
        shot("people")

        // A team nobody paid for yet has no seats to give.
        tap(app.buttons["Make a team"])
        wait(app.textFields["Name"]).tap()
        app.typeText("Home")
        app.buttons["Make team"].tap()
        _ = wait(text("Home: 0 seats paid for (2 asked for), not paid for yet."))
        shot("team")
        app.buttons["Add people"].tap()
        _ = wait(app.navigationBars["Add people"])
        _ = wait(app.staticTexts["Once it’s paid for, invite the people it pays for."])
        XCTAssertFalse(app.switches["Give them a seat in Home"].exists)
        app.buttons["Cancel"].tap()

        // Paid: bob gets its free seat, and a vault.
        try pay("paid")
        _ = wait(text("Home: 2 seats paid for, paid until"))
        app.buttons["Add people"].tap()
        find("bob")
        XCTAssertEqual(app.switches["Give them a seat in Home"].value as? String, "1")
        pick("Family", "Can view")
        shot("add-with-a-seat")
        tap(app.buttons["Invite"])
        _ = wait(app.staticTexts["Invited"])
        shot("invited")

        // No seat left: one more would charge the card, which only a button that says so does. Shared without one.
        try pay("subscribed")
        app.buttons["Add people"].tap()
        find("carol")
        let seat = app.switches["Give them a seat in Home"]
        let sells = seat.isEnabled
        if sells {
            for _ in 0..<3 where !app.buttons["Add a seat and invite"].exists { app.swipeUp() }
            _ = wait(text("One more seat costs"))
            XCTAssertTrue(app.buttons["Add a seat and invite"].isEnabled)
        } else {
            _ = wait(app.staticTexts["No seat is free in Home. Remove someone or cancel an invite first."])
        }
        shot(sells ? "add-buys-a-seat" : "add-no-seat")
        if sells { seat.switches.firstMatch.tap() }
        let share = app.buttons.matching(NSPredicate(format: "label == 'Share'")).firstMatch
        XCTAssertFalse(share.isEnabled, "nothing to share yet")
        pick("Family", "Can edit")
        shot("add-shares-only")
        tap(share)
        wait(button("carol")).tap()
        _ = wait(app.staticTexts["Vaults they can open"])
        XCTAssertEqual(wait(button("Access to Family")).value as? String, "Can edit")
        shot("carol")
        app.navigationBars["carol"].buttons.firstMatch.tap()

        // A link, with a vault for whoever signs up with it.
        app.buttons["Add people"].tap()
        wait(app.buttons["With a link"]).tap()
        if seat.exists && seat.isEnabled { seat.switches.firstMatch.tap() }
        pick("Family", "Can view")
        _ = wait(text("They get the vaults the next time you open Plaintext"))
        for _ in 0..<5 where !app.buttons["Make an invite link"].isHittable { app.swipeUp() }
        shot("add-a-link")
        tap(app.buttons["Make an invite link"])
        _ = wait(app.buttons["Copy invite"], 30)
        shot("link")
        app.buttons["Done"].tap()

        // Nobody has used it, so it's listed until it's taken back.
        tap(app.buttons["Copy link"])
        shot("unused-link")
        let row = wait(app.buttons["Take back"]).frame
        app.buttons["Take back"].tap()
        _ = wait(app.staticTexts["Nobody can sign up with it any more."])
        shot("take-back")
        app.buttons.matching(identifier: "Take back").allElementsBoundByIndex.first { $0.frame != row }?.tap()
        XCTAssertTrue(app.staticTexts["Invite link"].waitForNonExistence(timeout: 30))

        // bob's page stays open while he moves from one group to another behind it.
        tap(button("bob"))
        let access = wait(button("Access to Family"))
        XCTAssertEqual(access.value as? String, "Can view")
        access.tap()
        wait(app.buttons["Can edit"].firstMatch).tap()
        expectation(for: NSPredicate(format: "value == 'Can edit'"), evaluatedWith: access)
        waitForExpectations(timeout: 20)
        shot("bob")
        tap(app.buttons["Cancel invite"])
        XCTAssertTrue(app.buttons["Cancel invite"].waitForNonExistence(timeout: 20))
        tap(access)
        wait(app.buttons["Remove from vault"].firstMatch).tap()
        wait(app.buttons["Remove from Family"].firstMatch).tap()
        _ = wait(app.staticTexts["You share no vault with them."])
        tap(app.buttons["Disable bob"])
        shot("disable")
        wait(app.buttons["Disable"].firstMatch).tap()
        tap(app.buttons["Enable bob"])
        _ = wait(app.buttons["Disable bob"])
        // Shared with again from his page.
        tap(app.buttons["Share a vault"])
        _ = wait(app.navigationBars["Share with bob"])
        pick("Family", "Can view")
        shot("share-with-bob")
        tap(share)
        XCTAssertEqual(wait(access).value as? String, "Can view")

        shot("shared-from-his-page")
        app.navigationBars["bob"].buttons.firstMatch.tap()

        // In the team after all, then out of it and its vault in one go.
        app.buttons["Add people"].tap()
        find("bob")
        tap(app.buttons["Invite"])
        _ = wait(app.staticTexts["Invited"])
        try pay("joined")
        _ = wait(app.staticTexts["In your team"])
        shot("joined")
        tap(button("bob"))
        tap(app.buttons["Hand over the team"])
        _ = wait(text("They manage it from then on."))
        shot("hand-over")
        app.buttons["Cancel"].tap()
        tap(app.buttons["Remove from team"])
        _ = wait(app.switches["Also remove them from Family (each gets a new key)"])
        shot("remove-from-team")
        wait(app.navigationBars["Remove bob?"].buttons["Remove"]).tap()
        _ = wait(app.staticTexts["You share no vault with them."], 30)
        XCTAssertFalse(app.buttons["Remove from team"].exists)

        // Deleted: back to everyone, without him.
        tap(app.buttons["Disable bob"])
        wait(app.buttons["Disable"].firstMatch).tap()
        tap(app.buttons["Delete bob"])
        let pw = wait(app.secureTextFields["Password"])
        pw.tap()
        UIPasteboard.general.string = try XCTUnwrap(env["PT_PASSWORD"])
        pw.doubleTap()
        if app.menuItems["Paste"].waitForExistence(timeout: 3) { app.menuItems["Paste"].tap() } else { pw.typeText(env["PT_PASSWORD"]!) }
        app.navigationBars["Delete bob?"].buttons["Delete"].tap()
        _ = wait(app.buttons["Add people"], 60)
        XCTAssertTrue(button("bob").waitForNonExistence(timeout: 10))
        shot("deleted")

        // The other way in: beside the account's vaults.
        if UIDevice.current.userInterfaceIdiom == .pad {
            sidebar("Vaults and sharing") // out of Settings, and her People with it
            _ = wait(app.navigationBars["Vaults"])
            XCTAssertTrue(app.buttons["Add people"].waitForNonExistence(timeout: 5))
        } else {
            for bar in ["People", "alice@127.0.0.1:7984"] { app.navigationBars[bar].buttons.firstMatch.tap() }
            tap(app.buttons["Vaults and sharing"])
        }
        tap(app.buttons["People"].firstMatch)
        _ = wait(button("carol"))
        shot("from-vaults")
    }

    /// Each account over its vaults (ACCOUNTS=1), on iPhone (the vault menu) and iPad (the sidebar): alice's *New vault* and
    /// *People*, her page from her heading, then bob, added with a password of his own: after a restart only alice's
    /// opens, he's *Locked* there, and *Unlock* opens his page, which has his plan first once he's in.
    func testAccounts() throws {
        // In portrait an 11-inch iPad's sidebar lies over the pages it opens.
        if UIDevice.current.userInterfaceIdiom == .pad { XCUIDevice.shared.orientation = .landscapeLeft }
        app.launch()
        wait(app.buttons["Sign in"]).tap()
        try signInForm("alice", XCTUnwrap(env["PT_SECRET_KEY"]), XCTUnwrap(env["PT_PASSWORD"]))
        let bio = wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Turn on '")).firstMatch, 60)
        app.buttons["Not now"].tap()
        XCTAssertTrue(bio.waitForNonExistence(timeout: 20))
        let phone = app.tabBars.buttons["Settings"].waitForExistence(timeout: 15)
        /// A row of the vault menu or the sidebar, the `n`th that starts so.
        func row(_ start: String, _ n: Int = 0) -> XCUIElement {
            let p = NSPredicate(format: "label BEGINSWITH %@", start)
            return phone ? app.collectionViews.buttons.matching(p).element(boundBy: n) : app.collectionViews["Sidebar"].cells.containing(p).element(boundBy: n)
        }
        func open() {
            if phone { wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Vault: '")).firstMatch).tap() } else if app.buttons["Show Sidebar"].firstMatch.exists { app.buttons["Show Sidebar"].firstMatch.tap() }
            sleep(1)
        }
        open()
        shot("accounts")
        row("New vault").tap()
        wait(app.textFields["Name"]).tap()
        app.typeText("Trips")
        app.buttons["Create"].tap()
        _ = wait(phone ? app.buttons["Vault: Trips"] : app.navigationBars["Trips"])
        shot("made")
        open()
        row("People").tap()
        _ = wait(app.buttons["Add people"])
        shot("people")
        if phone { app.tabBars.buttons["Items"].tap() }
        open()
        row("alice").tap()
        _ = wait(app.staticTexts["Your fingerprint"])
        shot("account")

        if phone {
            // With her page open in Settings from its own list, the menu's People still opens, and Back goes to Settings.
            app.navigationBars.buttons.firstMatch.tap()
            wait(accountRow).tap()
            _ = wait(app.staticTexts["Your fingerprint"])
            app.tabBars.buttons["Items"].tap()
            open()
            row("People").tap()
            _ = wait(app.buttons["Add people"])
            shot("people-over-settings")
            for _ in 0..<3 where !(app.buttons["Add account"].exists && app.buttons["Add account"].isHittable) { app.navigationBars.buttons.firstMatch.tap(); sleep(1) }
        } else { open(); wait(app.buttons["Settings"].firstMatch).tap() }
        wait(app.buttons["Add account"]).tap()
        if app.buttons["Sign in"].waitForExistence(timeout: 3) { app.buttons["Sign in"].tap() }
        try signInForm("bob", XCTUnwrap(env["PT_OTHER_KEY"]), XCTUnwrap(env["PT_OTHER_PASSWORD"]))
        sleep(8)
        shot("added")
        app.terminate()
        app.launch()
        let pw = wait(app.secureTextFields.firstMatch, 30)
        pw.tap()
        pw.typeText(try XCTUnwrap(env["PT_PASSWORD"]) + "\n")
        XCTAssertTrue(pw.waitForNonExistence(timeout: 60))
        sleep(2)
        open()
        shot("locked")
        wait(row("Unlock")).tap()
        let his = wait(app.secureTextFields.firstMatch)
        shot("unlock")
        his.tap()
        his.typeText(try XCTUnwrap(env["PT_OTHER_PASSWORD"]) + "\n")
        let plan = wait(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Trial, until' OR value CONTAINS 'Trial, until'")).element(boundBy: 0), 60)
        XCTAssertLessThan(plan.frame.minY, wait(app.staticTexts["Your fingerprint"]).frame.minY)
        shot("unlocked")
        if phone { app.tabBars.buttons["Items"].tap() }
        open()
        _ = wait(row("People", 1))
        shot("both")
        // Signed out on his page: it's gone with him.
        row("bob").tap()
        let out = app.buttons["Sign out of this account"]
        for _ in 0..<5 where !(out.exists && out.isHittable) { app.swipeUp() }
        wait(out).tap()
        sleep(1)
        // The question's, over the devices' own.
        try XCTUnwrap(app.buttons.matching(identifier: "Sign out").allElementsBoundByIndex.last { $0.isHittable }).tap()
        XCTAssertTrue(out.waitForNonExistence(timeout: 10))
        if phone { _ = wait(app.buttons["Add account"]) } else { _ = wait(app.buttons["New item"]) }
        shot("signed-out")
    }

    /// The iPad's gear and sidebar (SIDEBAR=1), both ways up, and an unfolded iPhone Duo's (with HINGE): with Settings open
    /// and a page opened from it, each row of the sidebar shows its own page and nothing of Settings, and the gear opens it
    /// again. The same after a page opened from *Vaults and sharing*. On a Duo, folding and unfolding keeps Settings.
    func testSidebarLeavesSettings() throws {
        let duo = env["PT_HINGE"] != nil
        try signIn(autoFill: false)
        func bar(_ title: String) -> XCUIElement { app.navigationBars[title].firstMatch }
        // It hides a sidebar that lies over the columns, so what's in Settings can be tapped at once.
        func gear() {
            if app.buttons["Show Sidebar"].firstMatch.exists { app.buttons["Show Sidebar"].firstMatch.tap() }
            wait(app.buttons["settings"]).tap()
            _ = wait(bar("Settings"))
        }
        /// Taps what may be further down in a column (a Duo is short).
        func below(_ e: XCUIElement) {
            _ = e.waitForExistence(timeout: 5)
            for _ in 0..<4 where !(e.exists && e.isHittable) {
                for column in app.collectionViews.matching(NSPredicate(format: "label != 'Sidebar'")).allElementsBoundByIndex { column.swipeUp() }
            }
            wait(e).tap()
        }
        let account = app.staticTexts["Your fingerprint"]
        if duo { fold(true) }
        for way in duo ? [XCUIDevice.shared.orientation] : [UIDeviceOrientation.landscapeLeft, .portrait] {
            if !duo { XCUIDevice.shared.orientation = way; sleep(2) }
            let n = way == .portrait ? "portrait" : "landscape"
            for (name, title) in [("Family", "Family"), ("Inbox", "Inbox"), ("Vaults and sharing", "Vaults"), ("Watchtower", "Watchtower"), ("People", "People"), ("All items", "All items"), ("All items", "All items")] {
                gear()
                wait(accountRow).tap()
                _ = wait(account)
                shot("\(n)-settings")
                sidebar(name)
                XCTAssertTrue(bar(title).waitForExistence(timeout: 5), "\(name) doesn't show its page (\(n))")
                shot("\(n)-\(name)")
                XCTAssertFalse(bar("Settings").exists, "Settings stays over \(name) (\(n))")
                XCTAssertFalse(account.exists, "the account opened from Settings stays beside \(name) (\(n))")
            }
            for _ in 0..<2 { gear() } // the second from Settings itself
            wait(accountRow).tap()
            _ = wait(account)
            sidebar("Vaults and sharing")
            wait(app.buttons["People"].firstMatch).tap()
            _ = wait(app.buttons["Add people"])
            shot("\(n)-people-from-vaults")
            // What's opened from there goes too, and from an account's heading, two deep.
            sidebar(tap: app.collectionViews["Sidebar"].cells.containing(NSPredicate(format: "label BEGINSWITH 'alice'")).firstMatch)
            _ = wait(account)
            XCTAssertFalse(app.buttons["Add people"].exists, "People stays beside alice (\(n))")
            wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'People, '")).firstMatch).tap()
            _ = wait(app.buttons["Add people"])
            sidebar("Vaults and sharing")
            XCTAssertTrue(app.buttons["Add people"].waitForNonExistence(timeout: 5), "People stays beside Vaults (\(n))")
            for vault in ["Personal", "Family"] { // one in the other's place
                wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", vault + ", ")).firstMatch).tap()
                _ = wait(bar(vault))
            }
            below(app.buttons["Activity"].firstMatch)
            _ = wait(bar("Activity"))
            shot("\(n)-activity")
            sidebar("All items")
            _ = wait(bar("All items"))
            XCTAssertFalse(bar("Activity").exists, "a vault's Activity stays beside All items (\(n))")
            XCTAssertFalse(app.buttons["Add people"].exists, "People stays beside All items (\(n))")
            wait(app.staticTexts["Local site"].firstMatch).tap()
            _ = wait(app.staticTexts["alice@example.com"])
            shot("\(n)-item")
        }
        guard duo else {
            // Hidden by the gear in portrait, back where there's room.
            gear()
            XCUIDevice.shared.orientation = .landscapeLeft
            XCTAssertTrue(app.navigationBars["Plaintext"].buttons["Hide Sidebar"].waitForExistence(timeout: 5))
            shot("turned")
            XCUIDevice.shared.orientation = .portrait
            return
        }
        gear()
        fold(false)
        _ = wait(app.buttons["Add account"])
        shot("folded")
        fold(true)
        _ = wait(bar("Settings"))
        XCTAssertFalse(app.buttons["Items"].exists, "unfolded: the columns")
        fold(false)
    }

    /// Selecting many, kinds and tags (SELECT=1), on iPhone and iPad: *Select* two items, delete them with one Undo,
    /// show the Wi-Fi kind and the tag work from the vault menu (the iPad's sidebar), and rename the tag.
    func testSelectMany() throws {
        try signIn(autoFill: false)
        let menu = app.buttons["Vault: All items"]
        let phone = menu.waitForExistence(timeout: 5)
        func show(_ row: String) {
            if phone {
                wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Vault: '")).firstMatch).tap()
                wait(app.buttons[row == "work" ? "Tags" : "Categories"]).tap()
                // (The menu's: a category's chip over the list has the same name.)
                wait(app.collectionViews.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", row)).firstMatch).tap()
            } else {
                if row != "work", !app.staticTexts[row].exists { sidebar("Categories") }
                sidebar(row)
            }
        }
        if phone { menu.tap(); shot("vault-menu"); menu.tap() }
        wait(app.buttons["Select"]).tap()
        wait(app.staticTexts["GitHub"]).tap()
        wait(app.staticTexts["Figma"]).tap()
        _ = wait(app.staticTexts["2 items selected"])
        shot("two-selected")
        wait(app.buttons["Delete"].firstMatch).tap()
        _ = wait(app.staticTexts["Moved 2 items to Recently Deleted"])
        app.buttons["Undo"].tap()
        _ = wait(app.staticTexts["GitHub"])
        _ = wait(app.staticTexts["Figma"])
        // Merge… is off for a login and a Wi-Fi network, says why, and takes two logins from two vaults.
        wait(app.buttons["Select"]).tap()
        for row in ["GitHub", "Home Wi-Fi"] { wait(app.staticTexts[row]).tap() }
        _ = wait(app.staticTexts["Only items of the same type can be merged."])
        let merge = app.buttons["Merge…"].firstMatch
        XCTAssertFalse(merge.isEnabled)
        shot("merge-off")
        for row in ["Home Wi-Fi", "Old GitHub"] { wait(app.staticTexts[row]).tap() }
        wait(merge).tap()
        _ = wait(app.staticTexts["Merge 2 items into one?"])
        wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'GitHub' AND label CONTAINS 'Personal'")).firstMatch).tap()
        shot("merge")
        wait(app.navigationBars["Merge"].buttons["Merge"]).tap()
        // (Its toast is gone too soon to wait for.)
        XCTAssertTrue(app.staticTexts["Old GitHub"].waitForNonExistence(timeout: 30))
        shot("merged")
        show("Wi-Fi Networks")
        _ = wait(app.staticTexts["Home Wi-Fi"])
        XCTAssertTrue(app.staticTexts["Figma"].waitForNonExistence(timeout: 10))
        show("work")
        _ = wait(app.staticTexts["Figma"])
        shot("tag")
        wait(app.buttons["More actions"].firstMatch).tap()
        wait(app.buttons["Rename tag…"]).tap()
        let name = wait(app.alerts.textFields.firstMatch)
        XCTAssertEqual(name.value as? String, "work")
        name.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 4) + "job")
        wait(app.buttons["Rename"]).tap()
        _ = wait(app.staticTexts["Renamed the tag on 2 items"])
        _ = wait(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS '#job'")).firstMatch) // the title
        shot("renamed")
        // A tap still opens an item.
        wait(app.staticTexts["Figma"]).tap()
        _ = wait(app.buttons["Edit"])
        guard !phone else { return }
        // Beside the list, *Select* and ✕ leave the open item open, and the next tap opens another.
        wait(app.buttons["Select"]).tap()
        wait(app.staticTexts["GitHub"]).tap()
        _ = wait(app.staticTexts["1 item selected"])
        wait(app.buttons["Cancel"]).tap()
        // (The website: only the item itself shows it, not its row.)
        func site(_ s: String) -> XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", s)).firstMatch }
        _ = wait(site("https://figma.com"))
        wait(app.staticTexts["GitHub"]).tap()
        _ = wait(site("https://github.com"))
        sleep(1)
        XCTAssertTrue(site("https://github.com").exists, "GitHub stays open")
    }

    /// An element's average color on the screen, 0–255 each.
    func color(_ e: XCUIElement) throws -> (Int, Int, Int) {
        let image = try XCTUnwrap(CIImage(image: e.screenshot().image))
        let average = try XCTUnwrap(CIFilter(name: "CIAreaAverage", parameters: [kCIInputImageKey: image, kCIInputExtentKey: CIVector(cgRect: image.extent)])?.outputImage)
        var px = [UInt8](repeating: 0, count: 4)
        CIContext().render(average, toBitmap: &px, rowBytes: 4, bounds: CGRect(x: 0, y: 0, width: 1, height: 1), format: .RGBA8, colorSpace: CGColorSpace(name: CGColorSpace.sRGB))
        return (Int(px[0]), Int(px[1]), Int(px[2]))
    }

    /// What gets you to an item faster (FOLDS=1), on iPhone and iPad: the categories over the phone's list, an account's
    /// vaults and the tags folding away in the iPad's sidebar, a suggested tag in the editor, and a reused password's items.
    func testCategoriesTagsAndReused() throws {
        // In portrait an 11-inch iPad's sidebar lies over the list.
        if UIDevice.current.userInterfaceIdiom == .pad { XCUIDevice.shared.orientation = .landscapeLeft }
        try signIn(autoFill: false)
        let phone = app.tabBars.buttons["Settings"].waitForExistence(timeout: 5)
        let site = app.staticTexts["Local site"].firstMatch, wifi = app.staticTexts["Home Wi-Fi"].firstMatch
        _ = wait(site)
        if phone {
            let all = app.buttons["All items"], logins = app.buttons["Logins"], networks = app.buttons["Wi-Fi Networks"]
            XCTAssertTrue(wait(all).isSelected)
            shot("chips")
            // Drawn too, filled in green: a scroll view at the navigation bar can be there to tap and not to see.
            let (r, g, b) = try color(all)
            XCTAssertTrue(g > r + 20 && g > b + 10, "the chips aren't drawn: \(r) \(g) \(b)")
            app.swipeUp()
            XCTAssertTrue(all.isHittable, "they stay as the list scrolls")
            shot("chips-scrolled")
            app.swipeDown()
            for _ in 0..<3 where !networks.isHittable { logins.swipeLeft() }
            wait(networks).tap()
            XCTAssertTrue(site.waitForNonExistence(timeout: 10))
            XCTAssertTrue(wifi.exists && networks.isSelected)
            shot("chip-wifi")
            // The search stays from one to the next, also where nothing matches.
            let search = app.searchFields.firstMatch
            wait(search).tap()
            app.typeText("github")
            XCTAssertTrue(wifi.waitForNonExistence(timeout: 10))
            shot("chips-no-match")
            for _ in 0..<3 where !logins.isHittable { networks.swipeRight() }
            wait(logins).tap()
            _ = wait(app.staticTexts["GitHub"])
            XCTAssertEqual(search.value as? String, "github")
            shot("chips-search")
            let close = app.buttons.matching(NSPredicate(format: "label IN {'Cancel', 'close', 'Close'}")).firstMatch
            wait(close).tap()
            for _ in 0..<3 where !all.isHittable { logins.swipeRight() }
            wait(all).tap()
            // Not while selecting, nor over a tag's list.
            wait(app.buttons["Select"]).tap()
            XCTAssertTrue(logins.waitForNonExistence(timeout: 5))
            app.buttons["Cancel"].tap()
            _ = wait(logins)
            wait(app.buttons["Vault: All items"]).tap()
            shot("menu")
            wait(app.buttons["Tags"]).tap()
            shot("menu-tags")
            wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'work'")).firstMatch).tap()
            _ = wait(app.buttons["Vault: #work"])
            XCTAssertTrue(logins.waitForNonExistence(timeout: 5))
            shot("tag")
            wait(app.buttons["Vault: #work"]).tap()
            wait(app.collectionViews.buttons["All items"].firstMatch).tap()
        } else {
            let side = app.collectionViews["Sidebar"]
            let arrow = side.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Vaults, alice on '")).firstMatch
            let old = side.staticTexts["Old"].firstMatch
            sidebar("Old")
            _ = wait(app.navigationBars["Old"])
            XCTAssertEqual(wait(arrow).value as? String, "Expanded")
            shot("sidebar")
            arrow.tap()
            XCTAssertTrue(old.waitForNonExistence(timeout: 5))
            XCTAssertFalse(side.staticTexts["New vault"].exists)
            XCTAssertEqual(arrow.value as? String, "Collapsed")
            XCTAssertTrue(app.navigationBars["Old"].exists, "the list shown stays")
            sidebar("Tags")
            XCTAssertTrue(side.staticTexts["work"].waitForNonExistence(timeout: 5))
            shot("sidebar-folded")
            // The rest of the heading still opens the account.
            sidebar(tap: side.staticTexts["alice"].firstMatch)
            _ = wait(app.staticTexts["Your fingerprint"])
            XCTAssertFalse(old.exists)
            arrow.tap()
            _ = wait(old)
            sidebar("Tags")
            sidebar("work")
            _ = wait(app.staticTexts["GitHub"])
            sidebar("All items")
        }

        // The tags in use that the item hasn't, and the keyboard stays for the next.
        wait(app.staticTexts["GitHub"].firstMatch).tap()
        wait(app.buttons["Edit"].firstMatch).tap()
        let tags = app.textFields.matching(NSPredicate(format: "value BEGINSWITH 'work'")).firstMatch
        for _ in 0..<6 where !(tags.exists && tags.isHittable) { app.swipeUp() }
        // At its end, after "work".
        wait(tags).coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)).tap()
        app.typeText(", f")
        let family = app.buttons["family"].firstMatch
        XCTAssertTrue(wait(family).isHittable, "under the keyboard")
        shot("tag-suggested")
        family.tap()
        app.typeText("x")
        XCTAssertEqual(tags.value as? String, "work, family, x")
        shot("tag-picked")
        app.buttons["Cancel"].tap()
        wait(app.buttons["Discard changes"].firstMatch).tap()

        // Its note lists the others; *Show in Watchtower* and the count over the lists bring the group into view.
        let group = app.staticTexts["Same password in 3 items"]
        let show = app.buttons["Show in Watchtower"]
        _ = wait(show)
        _ = wait(app.staticTexts["GitHub (old)"].firstMatch)
        shot("note")
        show.tap()
        for _ in 0..<20 where !(group.exists && group.isHittable) { usleep(500_000) }
        XCTAssertTrue(group.isHittable, "the reused passwords in view")
        XCTAssertTrue(app.staticTexts["Reused passwords"].firstMatch.isHittable, "with its name over it")
        shot("shown-in-watchtower")
        for _ in 0..<4 { app.collectionViews.element(boundBy: app.collectionViews.count - 1).swipeDown() }
        let count = app.buttons.matching(NSPredicate(format: "label == '3, Reused'")).firstMatch
        for _ in 0..<4 where !(count.exists && count.isHittable) { app.swipeDown() }
        shot("watchtower")
        wait(count).tap()
        for _ in 0..<20 where !(group.exists && group.isHittable) { usleep(500_000) }
        XCTAssertTrue(group.isHittable, "the count brings them into view")
        let merge = app.buttons["Merge the copies of GitHub (old)"]
        for _ in 0..<3 where !(merge.exists && merge.isHittable) { app.swipeUp() }
        shot("reused")
        wait(merge).tap()
        _ = wait(app.staticTexts["Merge 2 items into one?"])
        shot("merge")
    }

    /// A share link's fields (LINK=1), on iPhone and iPad: all on to begin with, nothing to create with none on, and a
    /// link made with one left out, then listed under Your share links and deleted there.
    func testShareLinkFields() throws {
        try signIn(autoFill: false)
        wait(app.staticTexts["Local site"]).tap()
        let share = app.buttons["Share…"]
        if !share.waitForExistence(timeout: 5) { wait(app.buttons["More actions"].firstMatch).tap() }
        wait(share).tap()
        wait(app.buttons["Create a link"]).tap()
        let (name, password) = (app.switches["Username"], app.switches["Password"])
        for _ in 0..<4 where !password.isHittable { app.swipeUp() }
        XCTAssertEqual([name.value as? String, password.value as? String], ["1", "1"])
        shot("link-fields")
        let create = app.buttons["Create"]
        for label in ["Username", "Password", "Websites"] { app.switches[label].switches.firstMatch.tap() }
        XCTAssertFalse(create.isEnabled, "a link with nothing in it")
        password.switches.firstMatch.tap()
        shot("link-password-only")
        create.tap()
        _ = wait(app.buttons["Copy link"], 30)
        shot("link-made")
        // It's in the account's list, with what it shows, until it's deleted there.
        app.buttons["Done"].tap()
        if !share.waitForExistence(timeout: 5) { wait(app.buttons["More actions"].firstMatch).tap() }
        wait(share).tap()
        wait(app.buttons["Create a link"]).tap()
        let mine = app.buttons["Your share links"]
        for _ in 0..<6 where !(mine.exists && mine.isHittable) { app.swipeUp() }
        mine.tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Local site' AND label CONTAINS 'Shows Password'")).firstMatch)
        shot("links")
        app.buttons["Delete link"].tap()
        let sure = app.sheets.buttons["Delete link"]
        if sure.waitForExistence(timeout: 3) { sure.tap() } else { app.buttons.matching(identifier: "Delete link").allElementsBoundByIndex.last?.tap() }
        _ = wait(app.staticTexts["No share links are open right now. To make one, open an item and choose Share."])
        shot("links-deleted")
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

    /// The rating dialog (RATE=1, UI.md "Rating"), which a debug build always shows when asked for: not in an app first
    /// unlocked today, then after a copy in one that says it was long ago, and not again.
    func testRatingDialog() throws {
        let dialog = { [self] (t: TimeInterval) in
            let p = NSPredicate(format: "label BEGINSWITH 'Enjoying'"), end = Date().addingTimeInterval(t)
            repeat {
                if app.staticTexts.matching(p).firstMatch.exists || springboard.staticTexts.matching(p).firstMatch.exists { return true }
                usleep(300_000)
            } while Date() < end
            return false
        }
        func copy() {
            wait(app.staticTexts["alice@example.com"]).tap()
            _ = wait(app.staticTexts["Username copied"], 10)
        }
        try signIn(autoFill: false)
        wait(app.staticTexts["Local site"], 30).tap()
        copy()
        XCTAssertFalse(dialog(8), "asked on the first day")
        app.terminate()
        app.launchArguments += ["-rating.first", "0"]
        app.launch()
        wait(app.staticTexts["Local site"], 60).tap()
        XCTAssertFalse(dialog(6), "asked before anything was done")
        copy()
        XCTAssertTrue(dialog(15), "didn't ask")
        shot("rating-dialog")
        let later = NSPredicate(format: "label == 'Not Now'")
        for a in [app, springboard] where a.buttons.matching(later).firstMatch.exists { a.buttons.matching(later).firstMatch.tap(); break }
        sleep(2)
        copy()
        XCTAssertFalse(dialog(8), "asked twice")
        shot("rating-asked-once")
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
        wait(accountRow).tap()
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
            _ = wait(app.staticTexts[l["wifi"]!], 30) // the renamed items, once synced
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
        wait(accountRow).tap()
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

    /// A Wi-Fi item: its QR code only on a tap, holding exactly the name and password (read off the screen as a phone
    /// would), and its notes with their Markdown shown and everything else as typed.
    func testNotesAndWifiCode() throws {
        try signIn(autoFill: false)
        wait(app.staticTexts["Guest network"], 30).tap()
        let code = app.images["Wi-Fi QR code"]
        let show = wait(app.buttons["Show QR code"])
        XCTAssertFalse(code.exists, "the code holds the password: only on a tap")
        show.tap()
        _ = wait(code)
        // Out from under the tab bar, slowly: a swipe takes it off the top.
        let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.6))
        from.press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.35)), withVelocity: .slow, thenHoldForDuration: 0.5)
        shot("wifi-code")
        let detector = try XCTUnwrap(CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]))
        let seen = try detector.features(in: XCTUnwrap(CIImage(data: XCUIScreen.main.screenshot().pngRepresentation))).compactMap { ($0 as? CIQRCodeFeature)?.messageString }
        XCTAssertEqual(seen, [#"WIFI:T:WPA;S:Café\; \"5G\";P:p\;a\:s\,s\\w\";;"#])
        app.buttons["Hide QR code"].tap()
        XCTAssertFalse(code.waitForExistence(timeout: 2), "and hidden again")

        for _ in 0..<4 where !app.staticTexts["Old code: a*b*c_d_e\n<b>not html</b>"].isHittable { app.swipeUp() }
        shot("notes")
        for text in ["In the hall", "Reset it with a pin, slowly, then type admin#1*.", "manual (https://router.example/m)", "lights:\ngreen, then blue", "Old code: a*b*c_d_e\n<b>not html</b>"] {
            XCTAssertTrue(app.textViews.matching(NSPredicate(format: "value == %@", text)).firstMatch.exists, text)
        }
        app.links["manual"].tap()
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 10), "a link opens in the browser")
    }

    /// Nearby (NEARBY=1), on iPhone and iPad, with the position given as PT_LOCATION: at the item's place, somewhere else and
    /// refused, then *Use my current location* on another item, and the map only after its question.
    func testNearby() throws {
        app.launchEnvironment["PT_LOCATION"] = "52.5230,13.4140"
        try signIn(autoFill: false)
        func nearby() {
            let menu = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Vault: '")).firstMatch
            guard menu.waitForExistence(timeout: 5) else { return sidebar("Nearby") }
            menu.tap()
            wait(app.buttons["Nearby"].firstMatch).tap()
        }
        func text(_ part: String) -> XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", part)).firstMatch }
        nearby()
        _ = wait(app.buttons["Look again"])
        XCTAssertTrue(app.staticTexts["Gym locker"].exists, "the item saved there")
        XCTAssertFalse(app.staticTexts["Local site"].exists, "and only that")
        shot("nearby")
        // A phone's other tab lets the position go, and Nearby looks again on the way back.
        let items = app.tabBars.buttons["Items"]
        if items.exists {
            app.tabBars.buttons["Settings"].tap()
            wait(items).tap()
            _ = wait(app.staticTexts["Gym locker"])
        }
        app.staticTexts["Gym locker"].firstMatch.tap()
        _ = wait(app.buttons["Open in Apple Maps"])
        shot("nearby-item")
        app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Alexanderplatz 1'")).firstMatch.tap()
        _ = wait(text("copied"))
        XCTAssertEqual(app.state, .runningForeground, "a tap copies the place, and only the button sends it to a map")

        for (at, says) in [("48.8584,2.2945", "Nothing nearby"), ("denied", "Plaintext can’t see where you are")] {
            app.terminate()
            app.launchEnvironment["PT_LOCATION"] = at
            app.launch()
            _ = wait(app.buttons["New item"], 30)
            nearby()
            _ = wait(app.staticTexts[says])
            XCTAssertFalse(app.staticTexts["Gym locker"].exists)
            shot("nearby-" + (at == "denied" ? "denied" : "elsewhere"))
        }

        app.terminate()
        app.launchEnvironment["PT_LOCATION"] = "52.5230,13.4140"
        app.launch()
        _ = wait(app.buttons["New item"], 30)
        wait(app.staticTexts["Gym locker"]).tap()
        wait(app.buttons["Edit"]).tap()
        let here = wait(app.buttons["Use my current location"])
        for _ in 0..<4 where !here.isHittable { app.swipeUp() }
        here.tap()
        _ = wait(app.textFields.matching(NSPredicate(format: "value == 'Alexanderplatz 1, Berlin (52.52300, 13.41400)'")).firstMatch)
        shot("location-edit")
        app.buttons["Pick on a map…"].tap()
        _ = wait(text("Apple draws this map"))
        XCTAssertFalse(app.maps.firstMatch.exists, "no map before it's asked for")
        shot("map-asks")
        app.buttons["Show the map"].tap()
        _ = wait(app.buttons["Use this place"])
        sleep(3)
        shot("map")
        app.buttons["Use this place"].tap()
        app.buttons["Save"].tap()
        _ = wait(app.buttons["Open in Apple Maps"])
    }

    /// Your own item templates (TEMPLATES=1): one from an item, one from scratch, an item from it, and the template deleted.
    func testOwnTemplates() throws {
        try signIn(autoFill: false)
        func any(_ label: String) -> XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR label BEGINSWITH %@", label, label + ", ")).firstMatch }
        func newItem() { wait(app.buttons["New item"]).tap() }
        func reach(_ e: XCUIElement) -> XCUIElement {
            for _ in 0..<5 where !(e.exists && e.isHittable) { app.swipeUp() }
            return wait(e)
        }
        func rename(_ field: XCUIElement, _ to: String) {
            wait(field).tap()
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: (field.value as? String ?? "").count) + to)
        }
        // From the card: its fields without what's in them.
        wait(app.staticTexts["Visa"]).tap()
        wait(app.buttons["More actions"].firstMatch).tap()
        wait(app.buttons["Save as template"]).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Items made from it are of the kind Payment Card.'")).firstMatch)
        XCTAssertFalse(app.descendants(matching: .any).matching(NSPredicate(format: "value CONTAINS '4242' AND elementType == %d", XCUIElement.ElementType.textField.rawValue)).firstMatch.exists)
        rename(app.textFields["Name"], "Corporate card")
        shot("template-card")
        app.buttons["Save"].tap()
        if !app.buttons["New item"].waitForExistence(timeout: 5) || !app.buttons["New item"].isHittable { app.navigationBars.buttons.firstMatch.tap() }
        // From scratch, refused under a built-in kind's name.
        newItem()
        reach(app.buttons["New template"]).tap()
        rename(app.textFields["Name"], "Login")
        app.buttons["Plane"].tap()
        // The item's own sheet is under this one, with its Save.
        let save = app.navigationBars["New template"].buttons["Save"]
        save.tap()
        _ = wait(app.staticTexts["A built-in kind of item has that name."])
        rename(app.textFields["Name"], "Boarding pass")
        rename(app.textFields["Label"].firstMatch, "Gate")
        shot("template-new")
        save.tap()
        XCTAssertTrue(app.textFields["Name"].waitForNonExistence(timeout: 10))
        _ = reach(any("Corporate card"))
        shot("template-picker")
        reach(any("Boarding pass")).tap()
        wait(app.textFields["Title"]).tap()
        app.typeText("Rome")
        shot("template-item")
        app.buttons["Save"].tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Boarding pass'")).firstMatch)
        shot("template-made")
        if !app.buttons["New item"].isHittable { app.navigationBars.buttons.firstMatch.tap() }
        // Deleted, its item stays.
        newItem()
        reach(app.buttons["Options for Boarding pass"]).tap()
        wait(app.buttons["Delete"].firstMatch).tap()
        _ = wait(app.staticTexts["Items made from it stay as they are."])
        shot("template-delete")
        app.buttons.matching(identifier: "Delete").allElementsBoundByIndex.last?.tap()
        XCTAssertTrue(app.buttons["Options for Boarding pass"].waitForNonExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Options for Corporate card"].exists)
        app.buttons["Cancel"].tap()
        wait(app.staticTexts["Rome"].firstMatch).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Boarding pass'")).firstMatch)
        shot("template-stays")
    }

    /// *Generate key* in a new SSH Key item, *Import key* in another with a passphrase (a wrong one first), and what the
    /// item's page offers. autofill.sh checks both keys with ssh-keygen (SSH=1).
    func testSSHKeys() throws {
        try signIn(autoFill: false)
        func new(_ title: String) {
            wait(app.buttons["New item"]).tap()
            let kind = wait(app.staticTexts["SSH Key"])
            for _ in 0..<3 where !kind.isHittable { app.swipeUp() }
            kind.tap()
            wait(app.textFields["Title"]).tap()
            app.typeText(title)
        }
        func save() {
            app.buttons["Save"].tap()
            _ = wait(app.staticTexts["Public key"])
        }
        let print = app.descendants(matching: .any).matching(NSPredicate(format: "value BEGINSWITH 'SHA256:' OR label BEGINSWITH 'SHA256:'")).firstMatch
        new("Deploy key")
        wait(app.buttons["Generate key"]).tap()
        _ = wait(app.buttons["Ed25519 (recommended)"])
        shot("ssh-kinds")
        app.buttons["RSA 3072"].tap()
        _ = wait(print, 60)
        XCTAssertTrue(app.staticTexts["Hidden"].exists, "the editor shows it has a key")
        shot("ssh-generated")
        save()
        shot("ssh-item")
        let out = app.buttons["Save private key…"]
        for _ in 0..<3 where !out.isHittable { app.swipeUp() }
        out.tap()
        _ = wait(app.alerts["Save the private key as a file?"])
        shot("ssh-save")
        app.alerts.buttons["Cancel"].tap()
        if !app.buttons["New item"].isHittable { app.navigationBars.buttons.firstMatch.tap() }

        new("Laptop key")
        wait(app.buttons["Import key"]).tap()
        // By its label: the editor behind has a field that says the same.
        let paste = wait(app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Private key' AND (elementType == %d OR elementType == %d)", XCUIElement.ElementType.textView.rawValue, XCUIElement.ElementType.textField.rawValue)).firstMatch)
        paste.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        app.typeText(try XCTUnwrap(env["PT_SSH_KEY"]))
        shot("ssh-pasted")
        app.buttons["Import"].tap()
        let secret = wait(app.secureTextFields["Passphrase"])
        secret.tap()
        app.typeText("sesame\n")
        _ = wait(app.staticTexts["That isn't this key's passphrase."])
        shot("ssh-passphrase")
        secret.tap()
        app.typeText("open sesame\n") // a secure field starts over when it's tapped again
        _ = wait(print)
        shot("ssh-imported")
        save()
    }

    /// A field stays hidden when the revealed one before it is removed or moved below it, in the editor and on the item's
    /// page after a Save, and one that's revealed stays so while an SSH key adds fields to its section (#1861).
    func testRevealStaysWithItsField() throws {
        try signIn(autoFill: false)
        let options = app.buttons.matching(identifier: "Field options")
        let reveal = app.buttons.matching(identifier: "Reveal")
        func shown(_ value: String) -> XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "value == %@ OR label == %@", value, value)).firstMatch }
        func remove(_ i: Int) {
            let before = options.count
            options.element(boundBy: i).tap()
            wait(app.buttons["Remove field"]).tap()
            XCTAssertTrue(options.element(boundBy: before - 1).waitForNonExistence(timeout: 10))
        }
        func addPassword(_ value: String) {
            // Its words open the menu, not the middle of the row.
            app.buttons["Add field"].coordinate(withNormalizedOffset: CGVector(dx: 0.15, dy: 0.5)).tap()
            wait(app.buttons["Password"]).tap()
            let fields = app.secureTextFields
            _ = wait(fields.element(boundBy: 0))
            fields.element(boundBy: fields.count - 1).tap()
            app.typeText(value + "\n")
        }
        wait(app.buttons["New item"]).tap()
        let kind = wait(app.staticTexts["SSH Key"])
        for _ in 0..<3 where !kind.isHittable { app.swipeUp() }
        kind.tap()
        wait(app.textFields["Title"]).tap()
        app.typeText("Server\n")
        // Its public key and fingerprint go, for the new key to add them again.
        remove(2)
        remove(1)
        addPassword("one-secret")
        addPassword("two-secret")
        reveal.element(boundBy: 1).tap()
        _ = wait(shown("one-secret"))
        app.buttons["Generate key"].tap()
        wait(app.buttons["Ed25519 (recommended)"]).tap()
        _ = wait(app.staticTexts["Hidden"])
        XCTAssertTrue(options.element(boundBy: 4).waitForExistence(timeout: 10), "the key's fields are added")
        XCTAssertTrue(shown("one-secret").exists)
        XCTAssertFalse(shown("two-secret").exists)
        shot("reveal-key-made")
        remove(1)
        shot("reveal-removed")
        XCTAssertFalse(shown("two-secret").exists, "removing a revealed field shows the next one")

        addPassword("three-secret")
        reveal.element(boundBy: 1).tap()
        _ = wait(shown("two-secret"))
        // By the row's edge: a long press on a text field selects in it.
        let edge = { (i: Int, dy: CGFloat) in options.element(boundBy: i).coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 30 - options.element(boundBy: i).frame.minX, dy: dy)) }
        edge(1, 20).press(forDuration: 1.5, thenDragTo: edge(4, 40), withVelocity: .slow, thenHoldForDuration: 1)
        sleep(1)
        shot("reveal-moved")
        XCTAssertGreaterThan(shown("two-secret").frame.minY, app.secureTextFields.firstMatch.frame.minY, "moved below")
        XCTAssertFalse(shown("three-secret").exists, "moving a revealed field shows the one in its old place")

        app.buttons["Save"].tap()
        let page = app.buttons.matching(identifier: "Reveal password")
        wait(page.element(boundBy: 1)).tap()
        _ = wait(shown("two-secret"))
        page.firstMatch.tap()
        _ = wait(shown("three-secret"))
        app.buttons["Edit"].firstMatch.tap()
        _ = wait(options.element(boundBy: 4))
        remove(3)
        app.buttons["Save"].tap()
        XCTAssertTrue(app.buttons["Save"].waitForNonExistence(timeout: 10))
        XCTAssertTrue(shown("three-secret").waitForNonExistence(timeout: 10))
        shot("reveal-page")
        XCTAssertFalse(shown("two-secret").exists, "the page shows the field that took the revealed one's place")
    }

    /// *Remove section* in the editor (SECTIONS=1): an empty one goes at once, one that holds something asks first, the ones
    /// after it stay as they were, and one left without fields isn't there after a Save.
    func testRemoveSection() throws {
        try signIn(autoFill: false)
        let names = app.textFields.matching(identifier: "Section name")
        let removes = app.buttons.matching(identifier: "Remove section")
        func titles() -> [String] { names.allElementsBoundByIndex.map { $0.value as? String ?? "" } }
        func add(_ name: String, _ value: String) {
            let i = names.count
            app.buttons["Add section"].coordinate(withNormalizedOffset: CGVector(dx: 0.15, dy: 0.5)).tap()
            wait(names.element(boundBy: i)).tap()
            app.typeText(name + "\n")
            guard !value.isEmpty else { return }
            app.textFields.matching(identifier: "Value").element(boundBy: i).tap()
            app.typeText(value + "\n")
        }
        wait(app.buttons["New item"]).tap()
        wait(app.staticTexts["Secure Note"]).tap()
        wait(app.textFields["Title"]).tap()
        app.typeText("Sections\n")
        // Two at a time: rows off the screen aren't there to ask about.
        add("One", "first")
        add("Two", "")
        removes.element(boundBy: 1).tap()
        XCTAssertTrue(removes.element(boundBy: 1).waitForNonExistence(timeout: 10))
        XCTAssertEqual(titles(), ["One"], "an empty section goes at once")
        add("Three", "third")
        shot("sections")
        removes.element(boundBy: 0).tap()
        _ = wait(app.staticTexts["This also removes the fields in it."])
        shot("sections-asked")
        // The question's own button, over the form's.
        app.buttons.matching(NSPredicate(format: "label == 'Remove section'")).allElementsBoundByIndex.last?.tap()
        XCTAssertTrue(app.staticTexts["This also removes the fields in it."].waitForNonExistence(timeout: 10))
        XCTAssertEqual(titles(), ["Three"])
        XCTAssertEqual(app.textFields["Value"].firstMatch.value as? String, "third")
        add("Left empty", "")
        app.buttons.matching(identifier: "Field options").element(boundBy: 1).tap()
        wait(app.buttons["Remove field"]).tap()
        XCTAssertTrue(app.textFields.matching(identifier: "Value").element(boundBy: 1).waitForNonExistence(timeout: 10))
        shot("sections-left-empty")
        app.buttons["Save"].tap()
        XCTAssertTrue(app.buttons["Save"].waitForNonExistence(timeout: 10))
        shot("sections-page")
        wait(app.buttons["Edit"].firstMatch).tap()
        _ = wait(names.firstMatch)
        XCTAssertEqual(titles(), ["Three"])
        shot("sections-again")
        // The only one, and a new one in its place asks nothing by itself.
        removes.element(boundBy: 0).tap()
        _ = wait(app.staticTexts["This also removes the fields in it."])
        app.buttons.matching(NSPredicate(format: "label == 'Remove section'")).allElementsBoundByIndex.last?.tap()
        XCTAssertTrue(names.firstMatch.waitForNonExistence(timeout: 10))
        add("Four", "")
        XCTAssertFalse(app.staticTexts["This also removes the fields in it."].waitForExistence(timeout: 2))
        XCTAssertEqual(titles(), ["Four"])
    }

    /// Two items made related from one's page and opened from each other's, and item links: copied, then opened from
    /// outside over the list, over an open editor (asking first), bad and unknown ones, and with the app not running, where
    /// Face ID comes first.
    func testRelatedItemsAndItemLinks() throws {
        try signIn(autoFill: false)
        let site = try XCTUnwrap(env["PT_SITE_LINK"]), visa = try XCTUnwrap(env["PT_VISA_LINK"])
        func open(_ link: String) { XCUIDevice.shared.system.open(URL(string: link)!) }
        let username = app.staticTexts["alice@example.com"].firstMatch, card = app.staticTexts["Verification number"].firstMatch
        wait(app.staticTexts["Local site"].firstMatch, 30).tap()
        let add = app.buttons["Add related item"]
        for _ in 0..<6 where !add.isHittable { app.swipeUp() }
        shot("related-none")
        wait(add).tap()
        _ = wait(app.staticTexts["Pick an item in the same vault. Each will show the other on its page."])
        shot("related-pick")
        wait(app.sheets.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Visa'")).firstMatch.exists ? app.sheets.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Visa'")).firstMatch : app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Visa'")).allElementsBoundByIndex.last!).tap()
        let toVisa = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Visa'")).allElementsBoundByIndex.last
        shot("related")
        try XCTUnwrap(toVisa).tap()
        _ = wait(card)
        let back = app.staticTexts["Related items"]
        for _ in 0..<6 where !back.isHittable { app.swipeUp() }
        shot("related-other-end")
        XCTAssertTrue(back.exists, "the other item shows it too")
        wait(app.buttons["More actions"].firstMatch).tap()
        wait(app.buttons["Copy item link"]).tap()
        _ = wait(app.staticTexts["Link copied. It opens this item only for people who already have its vault."])

        open(site)
        _ = wait(username)
        shot("link-opened")
        wait(app.buttons["Edit"].firstMatch).tap()
        let title = wait(app.textFields["Title"])
        title.tap()
        title.typeText(" 2")
        open(visa)
        _ = wait(app.staticTexts["Discard your changes?"])
        shot("link-over-editor")
        // (The question can be a popover, closed by a tap beside it; not on the keyboard.)
        if app.buttons["Keep editing"].exists { app.buttons["Keep editing"].tap() } else { app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap() }
        XCTAssertTrue(app.staticTexts["Discard your changes?"].waitForNonExistence(timeout: 5), "the question closed")
        XCTAssertTrue(wait(title).exists, "the editor stays, with what was typed")
        let unknown = String(visa.dropLast(32)) + String(repeating: "0", count: 32)
        open(unknown)
        XCTAssertFalse(app.staticTexts["Discard your changes?"].waitForExistence(timeout: 6), "nothing closes for an item that isn't here")
        XCTAssertTrue(title.exists)
        wait(app.buttons["Generate a password"].firstMatch).tap()
        let use = wait(app.buttons["Use"].firstMatch)
        open(visa)
        XCTAssertFalse(app.staticTexts["Discard your changes?"].waitForExistence(timeout: 4), "it waits for the generator's sheet")
        use.tap()
        wait(app.buttons["Discard changes"]).tap()
        _ = wait(card)

        for bad in ["plaintext://item/123", "plaintext://item/\(visa.suffix(32))/\(visa.suffix(32))/reveal", "plaintext://unlock"] {
            open(bad)
            let said = app.staticTexts["That isn’t a link to an item in Plaintext."]
            _ = wait(said)
            app.buttons["Dismiss"].firstMatch.tap()
            XCTAssertTrue(said.waitForNonExistence(timeout: 5))
        }
        shot("still-here")
        open(unknown)
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'That link’s item isn’t in your vaults here.'")).firstMatch)
        shot("link-unknown")

        app.terminate()
        open(site)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        _ = wait(username, 30)
        shot("link-after-unlock")
    }

    /// One-time code links (`otpauth://totp/…`): over the list, into a login; the very same one again; over an editor with
    /// changes, into a login with another code; over a sheet and over its own; a new login; ones no code comes from; and
    /// locked. iOS opens them in Apple's Passwords until the person picks Plaintext in Settings, as this does first.
    func testCodeLinks() throws {
        // Turned sideways, the phone unfolds into the columns (the iPad's and Mac's layout).
        app.launchArguments += ["-foldOnTurn"]
        XCUIDevice.shared.orientation = .portrait
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        try signIn(autoFill: false)
        let settings = XCUIApplication(bundleIdentifier: "com.apple.Preferences")
        settings.launch()
        for label in ["General", "AutoFill & Passwords", "Set Up Codes In"] {
            let row = settings.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR label BEGINSWITH %@", label, label + ",")).firstMatch
            for _ in 0..<5 where !(row.exists && row.isHittable) { settings.swipeUp() }
            wait(row).tap()
        }
        shot("settings-codes-in") // Plaintext is offered, and Apple's stays the one picked
        wait(settings.buttons["Plaintext"].firstMatch).tap()
        shot("settings-codes")
        app.activate()
        func open(_ link: URL) { XCUIDevice.shared.system.open(link) }
        func link(_ site: String, _ user: String, _ secret: String) -> URL {
            URL(string: "otpauth://totp/\(site):\(user)%40example.com?secret=\(secret)&issuer=\(site)")!
        }
        let first = link("Local%20site", "alice", "JBSWY3DPEHPK3PXP"), other = link("Local%20site", "alice", "GEZDGNBVGY3TQOJQ"), new = link("ClearScore", "ann", "JBSWY3DPEHPK3PXP")
        let asks = app.staticTexts["Choose a login to add it to, then save."].firstMatch, discard = app.staticTexts["Discard your changes?"].firstMatch
        func row(_ title: String) -> XCUIElement? {
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", title)).allElementsBoundByIndex.last { $0.isHittable }
        }
        /// The question can be a popover, closed by a tap beside it (and beside an iPad's sheet).
        func keepEditing() {
            if app.buttons["Keep editing"].exists { app.buttons["Keep editing"].tap() } else { app.coordinate(withNormalizedOffset: CGVector(dx: 0.97, dy: 0.5)).tap() }
            XCTAssertTrue(discard.waitForNonExistence(timeout: 5), "the question closed")
        }
        /// The editor has `link` for its code.
        func has(_ link: URL) {
            let field = app.textFields.matching(NSPredicate(format: "value == %@", link.absoluteString)).firstMatch
            for _ in 0..<4 where !field.exists { app.swipeUp() }
            XCTAssertTrue(field.exists, "the editor has the link as it came")
        }

        open(first)
        _ = wait(asks)
        XCTAssertTrue(app.staticTexts["Local site · alice@example.com"].exists)
        shot("code-pick")
        wait(app.textFields["Search logins"]).tap()
        app.typeText("zzz")
        _ = wait(app.staticTexts["No matches"])
        shot("code-no-match")
        XCUIDevice.shared.orientation = .landscapeLeft
        XCTAssertTrue(wait(app.staticTexts["No matches"], 5).exists, "unfolding keeps the sheet and what was typed")
        shot("unfolded-code-pick")
        XCUIDevice.shared.orientation = .portrait
        app.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 3) + "alice")
        XCTAssertNil(row("Visa"), "only logins")
        try XCTUnwrap(row("Local site")).tap()
        _ = wait(app.textFields["Title"])
        has(first)
        shot("code-editor")
        wait(app.buttons["Cancel"].firstMatch).tap()
        _ = wait(discard)
        shot("code-asks")
        keepEditing()
        wait(app.buttons["Save"]).tap()
        _ = wait(app.buttons["Copy one-time code"].firstMatch)
        shot("code-saved")

        open(first)
        _ = wait(asks)
        try XCTUnwrap(row("Local site")).tap()
        XCTAssertTrue(app.staticTexts["Already saved in Plaintext"].waitForExistence(timeout: 20)) // a toast, gone too soon for `wait`
        XCTAssertTrue(asks.waitForNonExistence(timeout: 5))

        wait(app.buttons["Edit"].firstMatch).tap()
        let title = wait(app.textFields["Title"])
        title.tap()
        title.typeText(" 2")
        open(other)
        _ = wait(discard)
        wait(app.buttons["Discard changes"]).tap()
        _ = wait(asks)
        try XCTUnwrap(row("Local site")).tap()
        _ = wait(app.staticTexts["This login already has a one-time code. Saving replaces it."])
        has(other)
        shot("code-replaces")
        wait(app.buttons["Save"]).tap()
        _ = wait(app.buttons["Copy one-time code"].firstMatch)

        // Over a sheet with nothing to lose it comes once that closes, and a second link takes the first one's place.
        let add = app.buttons["Add related item"]
        for _ in 0..<6 where !add.isHittable { app.swipeUp() }
        wait(add).tap()
        let pick = wait(app.staticTexts["Pick an item in the same vault. Each will show the other on its page."])
        open(first)
        if pick.waitForExistence(timeout: 3), pick.isHittable { wait(app.buttons["Cancel"].firstMatch).tap() }
        _ = wait(asks)
        open(new)
        _ = wait(app.staticTexts["ClearScore · ann@example.com"])
        shot("code-new")
        wait(app.buttons["New login"]).tap()
        XCTAssertEqual(wait(app.textFields["Title"]).value as? String, "ClearScore")
        XCTAssertTrue(app.textFields.matching(NSPredicate(format: "value == 'ann@example.com'")).firstMatch.exists)
        shot("code-new-login")
        has(new)
        wait(app.buttons["Cancel"].firstMatch).tap()
        _ = wait(discard)
        keepEditing()
        wait(app.buttons["Save"]).tap()
        _ = wait(app.staticTexts["ann@example.com"].firstMatch)
        shot("code-new-saved")

        for bad in ["otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP", "otpauth://totp/x"] {
            open(URL(string: bad)!)
            let said = wait(app.staticTexts["That isn't a one-time code setup."])
            XCTAssertFalse(asks.exists)
            shot("code-bad")
            app.buttons["Dismiss"].firstMatch.tap()
            XCTAssertTrue(said.waitForNonExistence(timeout: 5))
        }

        app.terminate()
        open(new)
        _ = wait(asks, 60)
        shot("code-after-unlock")
        wait(app.buttons["Cancel"].firstMatch).tap()
        XCTAssertTrue(asks.waitForNonExistence(timeout: 5), "nothing to ask about")
    }

    /// An item's History (what each save changed, an earlier version read-only, Restore… asking first), deleting its
    /// passkey, merging two copies of a login, and dismissing the two-factor finding from Watchtower (Undo on the toast, Show again) and from the item.
    func testHistoryPasskeysAndDismiss() throws {
        // Turned sideways, the phone unfolds into the columns (the iPad's and Mac's layout).
        app.launchArguments += ["-foldOnTurn"]
        XCUIDevice.shared.orientation = .portrait
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        try signIn(autoFill: false)
        wait(app.staticTexts["webauthn.io"], 30).tap()
        let history = app.staticTexts["History"]
        for _ in 0..<6 where !history.isHittable { app.swipeUp() }
        _ = wait(app.staticTexts["Notes edited"].firstMatch)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Now · '")).firstMatch.exists, "the item as it is now")
        XCTAssertTrue(app.staticTexts["Plaintext keeps the last 10 versions."].exists)
        shot("history")
        wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Created'")).firstMatch).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Version from '")).firstMatch)
        XCTAssertFalse(app.staticTexts["second notes"].exists, "the oldest version has no notes")
        shot("version")
        let version = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Version from '")).firstMatch
        XCUIDevice.shared.orientation = .landscapeLeft
        XCTAssertTrue(wait(version, 5).exists, "unfolding closed the version")
        shot("unfolded-version")
        XCUIDevice.shared.orientation = .portrait
        XCTAssertTrue(wait(version, 5).exists, "folding closed the version")
        wait(app.buttons["Restore…"]).tap()
        _ = wait(app.staticTexts["The item goes back to how it was then. What it is now stays in its history."])
        shot("restore-asks")
        wait(app.alerts.buttons["Restore"]).tap()
        _ = wait(app.staticTexts["Version restored"])
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Version from '")).firstMatch.exists, "back on the item")
        for _ in 0..<6 where !history.isHittable { app.swipeUp() }
        XCTAssertTrue(wait(app.staticTexts["Notes removed"]).exists, "restored without the notes, as History says")

        let passkey = app.buttons["Delete the passkey for webauthn.io"]
        for _ in 0..<6 where !passkey.isHittable { app.swipeUp() }
        XCTAssertTrue(app.staticTexts["Passkeys"].exists)
        shot("passkeys")
        wait(passkey).tap()
        _ = wait(app.staticTexts["You won't be able to sign in to that site with it on any of your devices. This can't be undone."])
        wait(app.alerts.buttons["Delete"]).tap()
        _ = wait(app.staticTexts["Passkey deleted"])
        XCTAssertFalse(passkey.waitForExistence(timeout: 2), "the passkey is gone")

        let phone = app.tabBars.buttons["Watchtower"].exists
        func go(_ to: String) { if phone { wait(app.tabBars.buttons[to]).tap() } else { sidebar(to == "Items" ? "All items" : to) } }
        // Watchtower: two copies of a login made one, asking first.
        go("Watchtower")
        shot("watchtower")
        let merge = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Merge the copies of '")).firstMatch
        for _ in 0..<6 where !merge.isHittable { app.swipeUp() }
        shot("duplicates")
        wait(merge).tap()
        _ = wait(app.staticTexts["Merge 2 items into one?"])
        _ = wait(app.staticTexts["Their passwords are different. The one you keep stays in use, and the others go to its password history."])
        shot("merge")
        wait(app.buttons["Merge"]).tap()
        for _ in 0..<20 where merge.exists { usleep(500_000) } // its toast is gone too soon to wait for
        XCTAssertFalse(merge.exists, "one item is left")
        // Dismiss and Undo, then Dismiss and Show again.
        let available = app.staticTexts["Two-factor available"]
        for _ in 0..<6 where !available.isHittable { app.swipeUp() }
        let dismiss = app.buttons["Dismiss"].firstMatch, showAgain = app.buttons["Show again"]
        wait(dismiss).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Stopped suggesting two-factor for '")).firstMatch)
        wait(app.buttons["Undo"], 3).tap()
        for _ in 0..<4 { app.swipeUp() }
        XCTAssertFalse(showAgain.waitForExistence(timeout: 2), "Undo showed it again")
        wait(dismiss).tap()
        for _ in 0..<6 where !showAgain.firstMatch.isHittable { app.swipeUp() }
        shot("dismissed")
        wait(showAgain.firstMatch).tap()
        for _ in 0..<10 where showAgain.exists { usleep(300_000) }
        XCTAssertFalse(showAgain.exists, "shown again")
        // From the item's note.
        go("Items")
        if phone { wait(app.navigationBars.buttons.firstMatch).tap() } // back from webauthn.io
        wait(app.staticTexts["Local site"]).tap()
        wait(app.buttons["Dismiss"].firstMatch).tap()
        _ = wait(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Stopped suggesting two-factor for '")).firstMatch)
        XCTAssertFalse(app.staticTexts["This site offers two-factor authentication. Add a one-time code."].waitForExistence(timeout: 2), "the note went")
        shot("item-dismissed")
        go("Watchtower")
        for _ in 0..<6 where !showAgain.exists { app.swipeUp() }
        wait(showAgain.firstMatch).tap()
        for _ in 0..<10 where showAgain.exists { usleep(300_000) }
        XCTAssertFalse(showAgain.exists, "shown again")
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
        wait(accountRow).tap()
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
        wait(accountRow).tap()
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

    /// AutoFill → Passwords in a text field's menu (iOS 18): a card's number, picked in Plaintext's sheet, never its PIN.
    func testInsertsACardField() throws {
        try signIn()
        openInSafari(try XCTUnwrap(env["PT_SITE"]) + "card.html")
        let field = wait(safari.webViews.textFields.firstMatch, 30)
        field.tap()
        sleep(1)
        field.tap()
        shot("field-menu")
        let got = safari.webViews.staticTexts["Got 4242424242424242"]
        // The field's menu (menu items), the provider, then the card and its field in Plaintext's sheet (labels start with them).
        let end = Date().addingTimeInterval(90)
        while Date() < end, !got.exists {
            for l in ["AutoFill", "Passwords", "Plaintext", "Visa", "Number"] {
                if let b = find("label BEGINSWITH %@ AND elementType IN %@", l, [XCUIElement.ElementType.button, .menuItem, .cell].map(\.rawValue), timeout: 0.5), b.isHittable, b.frame.minY > 100 {
                    if l == "Number" {
                        // The card's fields: its number and code hidden, and never its PIN.
                        XCTAssertNotNil(find("label CONTAINS %@", "•••• 4242", timeout: 1))
                        XCTAssertNil(find("label BEGINSWITH 'PIN' OR label CONTAINS '9999' OR label CONTAINS '42424242'", timeout: 1))
                    }
                    b.tap()
                    shot("tap-\(l)")
                    dump()
                }
            }
        }
        XCTAssertTrue(got.exists)
        shot("inserted")
    }

    /// A sign-up's new login, saved to Plaintext when iOS offers to (iOS 26.2); apple/autofill.sh then finds it on the server.
    func testSavesANewLogin() throws {
        try signIn()
        openInSafari(try XCTUnwrap(env["PT_SITE"]) + "signup.html")
        wait(safari.webViews.textFields.firstMatch, 30).tap()
        safari.typeText("new@example.com")
        safari.webViews.secureTextFields.firstMatch.tap()
        safari.typeText("fresh-pass-77-x")
        safari.webViews.buttons["Sign up"].tap()
        sleep(3)
        shot("offer")
        // The system's offer, then Plaintext's own question.
        let end = Date().addingTimeInterval(60)
        while Date() < end, find("label == %@", "Save the login you just used on localhost?", timeout: 1) == nil {
            // Not a bare "Save": that's Plaintext's own button, for after the question.
            for l in ["Save Password", "Plaintext", "Continue"] {
                if let b = find("label == %@ AND elementType == %d", l, XCUIElement.ElementType.button.rawValue, timeout: 0.5), b.isHittable { b.tap(); shot("tap-\(l)"); dump() }
            }
        }
        shot("question")
        try XCTUnwrap(find("label == %@ AND elementType == %d", "Save", XCUIElement.ElementType.button.rawValue)).tap()
        // Saved: the sheet closes on the page.
        let gone = Date().addingTimeInterval(30)
        while Date() < gone, find("label == %@", "Save the login you just used on localhost?", timeout: 0.5) != nil { sleep(1) }
        shot("saved")
        XCTAssertNil(find("label == %@", "Save the login you just used on localhost?", timeout: 0.5))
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
        let registered = safari.webViews.staticTexts["Registered a passkey"]
        // Where it goes: alice's own login is picked; the same one in a vault an agent is in is listed, and says so when picked.
        for _ in 0..<20 where find("label ==[c] 'Where to save it'", timeout: 1) == nil {
            for l in ["Add Passkey", "Try again"] { find("label == %@ AND elementType == %d", l, XCUIElement.ElementType.button.rawValue, timeout: 0.5)?.tap() }
        }
        let own = try XCTUnwrap(find("label BEGINSWITH 'Local site'"))
        XCTAssertTrue(own.isSelected)
        shot("where")
        let shared = try XCTUnwrap(find("label BEGINSWITH 'Team site'"))
        XCTAssertFalse(shared.isSelected)
        shared.tap()
        XCTAssertNotNil(find("label == 'Everyone in Team will be able to use this passkey too: deploy-bot.'"))
        shot("where-shared")
        // One without a website, by a search.
        try XCTUnwrap(find("elementType == %d", XCUIElement.ElementType.searchField.rawValue)).tap()
        try XCTUnwrap(find("elementType == %d", XCUIElement.ElementType.searchField.rawValue)).typeText("old")
        let old = try XCTUnwrap(find("label BEGINSWITH 'Old shop'"))
        shot("where-search")
        old.tap()
        XCTAssertTrue(try XCTUnwrap(find("label BEGINSWITH 'Old shop'")).isSelected)
        shot("where-found")
        try XCTUnwrap(find("label BEGINSWITH 'Local site'")).tap()
        through(registered, labels: ["Save passkey"])
        XCTAssertTrue(registered.exists)
        shot("registered")
        safari.webViews.buttons["Sign in"].tap()
        sleep(3)
        shot("sign-in-sheet")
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

    /// On the real filekey.app, which makes its encryption keys from a passkey's PRF output: a passkey made in Apple's
    /// Passwords, exported to Plaintext, gives FileKey the same identity from there.
    func testFileKeyWithAPasskeyFromPasswords() throws {
        let web = safari.webViews.firstMatch
        func button(_ label: String) -> XCUIElement { web.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@ AND elementType IN %@", label, [XCUIElement.ElementType.button.rawValue, XCUIElement.ElementType.link.rawValue])).firstMatch }
        /// Unlocks FileKey and returns its fingerprint ("434D E5AB").
        func unlock(_ tag: String) -> String {
            openInSafari("https://filekey.app/web/")
            wait(button("Unlock"), 60).tap()
            sleep(3)
            shot("\(tag)-sheet")
            dump()
            let menu = web.descendants(matching: .any).matching(NSPredicate(format: "label == 'Your FileKey'")).firstMatch
            // The simulator never lists our passkeys itself (it says AutoFill is off).
            let more = find("label == %@", "More from Plaintext…", timeout: tag == "plaintext" ? 15 : 3)
            if tag == "plaintext" { XCTAssertNotNil(more, "the sheet isn't Plaintext's") } // else Apple's Passwords could answer again
            if let more {
                more.tap()
                find("label == %@", "Continue", timeout: 3)?.tap()
            }
            through(menu, labels: ["Use Passkey", "Try again", "Sign in with the passkey for FileKey"])
            wait(menu).tap()
            let print = web.staticTexts.matching(NSPredicate(format: "label MATCHES '[0-9A-F]{4} [0-9A-F]{4}.*'")).firstMatch
            let shown = String(wait(print).label.prefix(9))
            shot("\(tag)-unlocked")
            return shown
        }
        // Apple's Passwords makes the passkey, before Plaintext is signed in.
        openInSafari("https://filekey.app/web/")
        wait(button("Create"), 60).tap()
        sleep(3)
        shot("create-sheet")
        let created = web.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Passkey created'")).firstMatch
        through(created, labels: ["Continue", "Add Passkey", "Create Passkey", "Save"])
        XCTAssertTrue(created.exists)
        let apple = unlock("apple")

        try signIn(onlyPlaintext: true)
        let pw = XCUIApplication(bundleIdentifier: "com.apple.Passwords")
        pw.launch()
        // Its first-run screens: what it is, AutoFill (off by now), notifications.
        for _ in 0..<20 where !(pw.buttons["More…"].exists && pw.buttons["More…"].isHittable) {
            for b in [springboard.buttons["Don’t Allow"], pw.buttons["Not Now"], pw.buttons["Continue"]] where b.exists && b.isHittable { b.tap() }
            sleep(1)
        }
        exportFromPasswords("filekey")
        wait(app.buttons["Import"]).tap()
        sleep(3)
        shot("imported")

        XCTAssertEqual(unlock("plaintext"), apple)
    }
}
