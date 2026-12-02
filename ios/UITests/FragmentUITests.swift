import CryptoKit
import XCTest

/// What the app shows with no server behind it. Flows against a real
/// platform (`cargo xtask dev`, paired through `/cli`) are their own suite.
@MainActor
final class FragmentUITests: XCTestCase {
    private func screenshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = name; shot.lifetime = .keepAlways; add(shot)
    }

    /// A UI test's launch keeps a store of its own and reaches loopback
    /// alone (`--ui-test`): even an approved account past loopback saved
    /// there is never used, so it asks for the server, and a server that
    /// does not answer says so, leaving the screen to try again.
    func testConnectAsksForTheServerAndSaysWhenItIsUnreachable() throws {
        let app = XCUIApplication()
        // a closed port on this machine: nothing answers it
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", "https://finite.example", "--pair-server", "http://127.0.0.1:9"]
        app.launch()
        let changeServer = app.buttons["changeServer"]
        XCTAssertTrue(changeServer.waitForExistence(timeout: 10), "a saved account past loopback is never loaded")
        changeServer.tap()
        let server = app.textFields["accountServer"]
        XCTAssertTrue(server.waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["This launch reaches only this machine."].exists)
        XCTAssertFalse(app.buttons["forgetAccount"].exists)
        // never ask any other server than the closed port
        guard server.value as? String == "http://127.0.0.1:9" else {
            return XCTFail("Connect shows \(server.value ?? "nothing"), not the --pair-server address")
        }
        XCTAssertFalse(app.buttons["tryPreview"].exists, "there is no unsigned preview")
        screenshot(app, "Connect")
        app.buttons["pairAccount"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS[c] %@", "could not connect")).firstMatch.waitForExistence(timeout: 20))
        XCTAssertFalse(app.staticTexts["pairingCode"].exists)
        XCTAssertTrue(app.buttons["pairAccount"].isEnabled)
    }

    /// Home's composer rests above the keyboard as Home opens, and again
    /// after Your Apps and Back: the keyboard Home takes back as it returns
    /// waits for Back's transition to end, so Home's layout makes room for
    /// it. An approved account at a closed loopback port is Home with
    /// nothing behind it.
    func testHomesComposerStaysAboveTheKeyboardAfterYourApps() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", "http://127.0.0.1:9"]
        app.launch()
        let composer = app.textViews["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "Home, its saved account approved")
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "Home opens with the keyboard")
        aboveTheKeyboard(composer, keyboard, "as Home opens")
        screenshot(app, "Home")

        app.buttons["yourApps"].tap()
        XCTAssertTrue(app.navigationBars["Your Apps"].waitForExistence(timeout: 5))
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), "Your Apps has no keyboard")
        app.navigationBars["Your Apps"].buttons.element(boundBy: 0).tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "Home takes the keyboard back")
        aboveTheKeyboard(composer, keyboard, "after Your Apps and Back")
        screenshot(app, "Home after Your Apps")
    }

    /// Paul's sequence: from Your Apps, open a sheet (here Add an app, which
    /// needs no server) and close it, then Back to Home. The keyboard waits
    /// for Home itself: it never rises over Your Apps as the sheet goes, and
    /// back on Home the composer rests above it.
    func testHomesComposerStaysAboveTheKeyboardAfterASheetFromYourApps() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", "http://127.0.0.1:9"]
        app.launch()
        let composer = app.textViews["composer"], keyboard = app.keyboards.firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "Home, its saved account approved")
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "Home opens with the keyboard")

        app.buttons["yourApps"].tap()
        XCTAssertTrue(app.navigationBars["Your Apps"].waitForExistence(timeout: 5))
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), "Your Apps has no keyboard")
        app.buttons["app-add-app"].tap()
        let sheet = app.navigationBars["Add an app"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 5))
        sheet.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
            .press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.98)))
        XCTAssertTrue(sheet.waitForNonExistence(timeout: 5), "the sheet closed")
        XCTAssertTrue(app.navigationBars["Your Apps"].exists)
        // the keyboard is Home's alone: none rises over Your Apps
        XCTAssertFalse(keyboard.waitForExistence(timeout: 2), "no keyboard over Your Apps once the sheet closes")
        screenshot(app, "Your Apps after a sheet")

        app.navigationBars["Your Apps"].buttons.element(boundBy: 0).tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "Home takes the keyboard back")
        aboveTheKeyboard(composer, keyboard, "after a sheet from Your Apps, and Back")
        screenshot(app, "Home after a sheet from Your Apps")
    }

    /// Words that wrap take the composer's whole width, its buttons a row
    /// beneath them; back on one line, they sit between the buttons again.
    /// Right at the wrap point it changes once each way, and the keyboard
    /// stays up throughout: every word typed lands in the field.
    func testComposerWordsTakeTheFullWidthOnceTheyWrap() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", "http://127.0.0.1:9"]
        app.launch()
        let composer = app.textViews["composer"], attach = app.buttons["attach"], send = app.buttons["send"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "Home, its saved account approved")
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "Home opens with the keyboard")

        var typed = "Hello"
        composer.typeText(typed)
        XCTAssertTrue(send.waitForExistence(timeout: 5))
        expect(app, oneRow: true, composer, attach, send, "one line")
        screenshot(app, "Composer one line")
        // a word at a time to the wrap point: the first that wraps stacks it
        while beside(composer, attach), typed.count < 200 { composer.typeText(" wrap"); typed += " wrap" }
        expect(app, oneRow: false, composer, attach, send, "wrapped onto a second line")
        composer.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 5))
        typed.removeLast(5)
        expect(app, oneRow: true, composer, attach, send, "the wrapping word deleted")
        composer.typeText(" wrap"); typed += " wrap"
        expect(app, oneRow: false, composer, attach, send, "the wrapping word typed again")

        for line in 2...6 { composer.typeText("\nLine \(line)"); typed += "\nLine \(line)" }
        expect(app, oneRow: false, composer, attach, send, "six lines")
        aboveTheKeyboard(composer, keyboard, "six lines")
        screenshot(app, "Composer six lines")
        XCTAssertEqual(composer.value as? String, typed, "every key reached the field: it kept the keyboard")

        composer.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: typed.count - 5))
        expect(app, oneRow: true, composer, attach, send, "back to one line")
        XCTAssertEqual(composer.value as? String, "Hello")
        aboveTheKeyboard(composer, keyboard, "back to one line")
    }

    /// Whether the field sits to the right of the + (one row), not above it.
    private func beside(_ field: XCUIElement, _ attach: XCUIElement) -> Bool { field.frame.minX >= attach.frame.maxX - 0.5 }

    /// Waits for the composer's one row (the field between its buttons), or
    /// its two (the field across the buttons' full span, the buttons under it).
    private func expect(_ app: XCUIApplication, oneRow: Bool, _ field: XCUIElement, _ attach: XCUIElement, _ send: XCUIElement, _ when: String) {
        let laidOut = NSPredicate { _, _ in
            let f = field.frame, a = attach.frame, s = send.frame
            if oneRow { return self.beside(field, attach) && f.maxX <= s.minX + 0.5 && abs(f.maxY - a.maxY) < 1 }
            // the full span less the field's margin either side (`ComposerLayout.inset`)
            return f.maxY <= a.minY + 0.5 && f.maxY <= s.minY + 0.5 && f.width >= s.maxX - a.minX - 2 * 8 - 1
        }
        let settled = XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: laidOut, object: nil)], timeout: 5)
        XCTAssertEqual(settled, .completed, "\(when): field \(field.frame), + \(attach.frame), send \(send.frame)")
        if settled != .completed { screenshot(app, "Composer \(when)") }
        XCTAssertTrue(app.keyboards.firstMatch.exists, "\(when): the keyboard stays up")
    }

    /// Waits for `field` to rest wholly above `keyboard`, as the keyboard
    /// and the layout around it settle.
    private func aboveTheKeyboard(_ field: XCUIElement, _ keyboard: XCUIElement, _ when: String) {
        let above = NSPredicate { _, _ in field.exists && keyboard.exists && field.frame.maxY <= keyboard.frame.minY + 0.5 }
        let settled = XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: above, object: nil)], timeout: 5)
        XCTAssertEqual(settled, .completed, "\(when): the composer ends at \(field.frame.maxY), the keyboard begins at \(keyboard.frame.minY)")
    }

    /// The boundary holds for the address Connect starts with, too: a test
    /// launch tapping Connect for Finite's own server asks nothing of it.
    func testATestLaunchRefusesAServerPastLoopback() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test"]
        app.launch()
        let changeServer = app.buttons["changeServer"]
        XCTAssertTrue(changeServer.waitForExistence(timeout: 10))
        changeServer.tap()
        let server = app.textFields["accountServer"]
        XCTAssertTrue(server.waitForExistence(timeout: 5))
        XCTAssertEqual(server.value as? String, "https://finite.chat")
        app.buttons["pairAccount"].tap()
        XCTAssertTrue(app.staticTexts["This launch reaches only this machine."].waitForExistence(timeout: 5))
        XCTAssertFalse(app.staticTexts["pairingCode"].exists)
    }

    /// The sidebar, against a real platform as the notices' tests are (a dev
    /// stack's person with an agent, signed by a key it approved ahead): an
    /// agent's round New chat opens a chat with them at once, empty and
    /// ready to write in, listed under them; the search at its foot opens
    /// Home; a swipe to the left closes it, over the page it was opened on.
    func testTheSidebarStartsAChatWithAnAgentSearchesAndClosesByASwipe() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"] else {
            throw XCTSkip("no dev stack named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let show = app.buttons["sidebar"]
        XCTAssertTrue(show.waitForExistence(timeout: 30), "Home, signed in")
        show.tap()
        let newChat = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "agentNewChat-")).firstMatch
        XCTAssertTrue(newChat.waitForExistence(timeout: 30), "an agent's New chat")
        let agent = String(newChat.identifier.dropFirst("agentNewChat-".count))
        XCTAssertTrue(app.buttons["agentMenu-\(agent)"].exists, "beside its pill")
        XCTAssertTrue(app.buttons["sidebarSearch"].exists, "search at the foot")
        let chats = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "sidebarChat-"))
        let before = Set(chats.allElementsBoundByIndex.map(\.identifier))
        screenshot(app, "Sidebar")

        newChat.tap()
        XCTAssertTrue(newChat.waitForNonExistence(timeout: 5), "the sidebar goes")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 30), "the new chat opens ready to write in")
        XCTAssertTrue(app.textViews["composer"].exists)
        XCTAssertFalse(app.buttons["homeSettings"].exists, "a chat, not Home")
        screenshot(app, "A new chat, empty")
        show.tap()
        XCTAssertTrue(newChat.waitForExistence(timeout: 10))
        let made = Set(chats.allElementsBoundByIndex.map(\.identifier)).subtracting(before)
        XCTAssertEqual(made.count, 1, "one chat more, listed")
        XCTAssertTrue(app.staticTexts["No messages yet"].exists, "listed empty")

        app.buttons["sidebarSearch"].tap()
        XCTAssertTrue(newChat.waitForNonExistence(timeout: 5), "the sidebar goes")
        XCTAssertTrue(app.buttons["homeSettings"].waitForExistence(timeout: 10), "search opens Home")

        show.tap()
        XCTAssertTrue(newChat.waitForExistence(timeout: 10))
        app.swipeLeft()
        XCTAssertTrue(newChat.waitForNonExistence(timeout: 5), "a swipe to the left closes it")
        XCTAssertTrue(app.buttons["homeSettings"].exists, "over the page it was opened on")
    }

    /// At the largest text size, as above: an agent's name wraps and its
    /// pill grows, so two agents named alike are told apart. A pill held to
    /// one control's height cut a name to its first word.
    func testAtTheLargestTextSizeAnAgentsNameWrapsBesideItsNewChat() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"] else {
            throw XCTSkip("no dev stack named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key,
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        XCTAssertTrue(app.buttons["sidebar"].waitForExistence(timeout: 30), "Home, signed in")
        app.buttons["sidebar"].tap()
        let pills = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", "agentMenu-"))
        XCTAssertTrue(pills.firstMatch.waitForExistence(timeout: 30), "an agent's pill")
        screenshot(app, "Sidebar, the largest text")
        // the longest name: one like "Turbo Quasar 486" takes two lines or more at this size
        guard let pill = pills.allElementsBoundByIndex.max(by: { $0.label.count < $1.label.count }), pill.label.count >= 12 else {
            throw XCTSkip("no agent named long enough to wrap")
        }
        let newChat = app.buttons["agentNewChat-" + pill.identifier.dropFirst("agentMenu-".count)]
        XCTAssertGreaterThan(pill.frame.height, newChat.frame.height * 1.5, "its name wraps, the pill grows")
        XCTAssertTrue(newChat.isHittable, "its New chat beside it")
    }

    /// What the person is told (FIN-458), against a real platform: a dev
    /// stack (`cargo xtask dev`, its port forwarded to this Mac) whose
    /// person's computer has an update ready and saves that fail, signed as
    /// that person by a key it approved ahead. Its notices stack over Home;
    /// a tap fans them out, in the server's words, the warning saying when it
    /// stops and the platform's own words, each with its actions, and the X
    /// folds them back. They're Home's alone: Your Apps has none, and Settings
    /// has a Notices row counting them that opens them too. Later is the update's,
    /// and the update goes; one left, the fan stays, "1 Notice". Named by `TEST_RUNNER_FRAGMENT_UITEST_SERVER` and
    /// `TEST_RUNNER_FRAGMENT_UITEST_KEY` (the key's 64 hex); skipped without.
    func testTheComputersNoticesShowAndTheirActionsWork() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"] else {
            throw XCTSkip("no dev stack named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key]
        app.launch()
        // a new simulator's first keyboard offers its tip, over Home
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let notice = { (id: String) in app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", "notice:\(id)")).firstMatch }
        let update = notice("update:"), unsaved = notice("unsaved")
        let stack = app.descendants(matching: .any)["noticesStack"], close = app.buttons["noticesClose"]
        let fan = { stack.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.4)).tap() }
        XCTAssertTrue(stack.waitForExistence(timeout: 30), "the two told, stacked")
        screenshot(app, "Notices stacked")
        fan()
        XCTAssertTrue(update.waitForExistence(timeout: 10), "fanned: the update ready")
        XCTAssertTrue(unsaved.waitForExistence(timeout: 10), "and the saves failing")
        XCTAssertTrue(app.staticTexts["An update is ready for your computer"].exists)
        XCTAssertTrue(app.staticTexts["Your computer can't save right now"].exists)
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "If it still can't, it stops in about")).firstMatch.exists, "when it stops, in the server's words")
        XCTAssertTrue(update.buttons["Restart"].exists && update.buttons["Later"].exists)
        XCTAssertTrue(unsaved.buttons["Restart now"].exists)
        screenshot(app, "Notices, light")
        // the system's appearance applies a moment after it is set: the shot waits for it
        XCUIDevice.shared.appearance = .dark
        _ = XCTWaiter.wait(for: [XCTestExpectation(description: "dark, drawn")], timeout: 2)
        screenshot(app, "Notices, dark")
        XCUIDevice.shared.appearance = .light
        _ = XCTWaiter.wait(for: [XCTestExpectation(description: "light, drawn")], timeout: 2)
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 5), "the X folds them back")
        // Home's alone: none over a page pushed on it (Your Apps)
        app.buttons["yourApps"].tap()
        XCTAssertTrue(app.navigationBars["Your Apps"].waitForExistence(timeout: 5))
        XCTAssertFalse(stack.exists, "no band over Your Apps")
        app.navigationBars["Your Apps"].buttons.element(boundBy: 0).tap()
        XCTAssertTrue(stack.waitForExistence(timeout: 5), "and back on Home")
        // Settings: a row, counting them, opens them
        app.buttons["homeSettings"].tap()
        let row = app.buttons["noticesRow"]
        XCTAssertTrue(row.waitForExistence(timeout: 5), "Settings' Notices row")
        XCTAssertFalse(stack.exists, "no band over Settings")
        screenshot(app, "Settings' Notices row")
        row.tap()
        XCTAssertTrue(app.staticTexts["2 Notices"].waitForExistence(timeout: 5), "counted in the title")
        XCTAssertTrue(update.buttons["Later"].waitForExistence(timeout: 5))
        update.buttons["Later"].tap()
        XCTAssertTrue(update.waitForNonExistence(timeout: 20), "Later: the update is told no more")
        XCTAssertTrue(app.staticTexts["1 Notice"].waitForExistence(timeout: 5), "one left: the fan stays, counting it")
        XCTAssertTrue(unsaved.exists, "the other stays")
        screenshot(app, "After Later")
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 5))
    }

    /// At the largest text size, as above: a notice's title still shows, and
    /// Home's own bar stays on the screen. Its main action, on one line
    /// beside the title, once took the title's room and pushed the page
    /// past the screen's edges, the sidebar's button and Your Apps with it.
    func testAtTheLargestTextSizeANoticeKeepsItsTitleAndThePageItsBar() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"] else {
            throw XCTSkip("no dev stack named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key,
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let title = app.staticTexts["Your computer can't save right now"]
        XCTAssertTrue(title.waitForExistence(timeout: 30), "the saves failing, told")
        let screen = app.windows.firstMatch.frame
        screenshot(app, "Notices, the largest text")
        XCTAssertGreaterThan(title.frame.width, screen.width / 3, "its title has room")
        for bar in ["sidebar", "yourApps"] {
            XCTAssertTrue(screen.contains(app.buttons[bar].frame), "\(bar) on the screen")
        }
    }

    /// An invite (FIN-458), against a real platform as above: someone shared
    /// an app titled `TEST_RUNNER_FRAGMENT_UITEST_INVITE` with this person's
    /// email. It is told over Home like any notice, from whom and as what;
    /// Accept opens the app, its answer naming its page, and the invite goes.
    func testAnInviteIsToldAndItsAcceptOpensTheApp() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"], let title = env["FRAGMENT_UITEST_INVITE"] else {
            throw XCTSkip("no dev stack or invite named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY, FRAGMENT_UITEST_INVITE)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let invite = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", "notice:invite:")).firstMatch
        XCTAssertTrue(invite.waitForExistence(timeout: 30), "the invite is told")
        // one notice, one line: a tap opens its words and its other answers
        invite.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5)).tap()
        XCTAssertTrue(invite.buttons["Decline"].waitForExistence(timeout: 5), "opened")
        XCTAssertTrue(app.staticTexts[title].exists, "titled as it was sent")
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label ENDSWITH %@", "invited you to edit it.")).firstMatch.exists, "from whom, and as what")
        XCTAssertTrue(invite.buttons["Accept"].exists && invite.buttons["Decline"].exists)
        screenshot(app, "Invite")
        invite.buttons["Accept"].tap()
        XCTAssertTrue(app.navigationBars[title].waitForExistence(timeout: 30), "Accept opens the app its answer names")
        screenshot(app, "Invite accepted")
        XCTAssertTrue(invite.waitForNonExistence(timeout: 10), "and the invite is told no more")
    }

    /// An invite accepted from the full screen, beside another notice, as
    /// above: someone shared a chat titled `TEST_RUNNER_FRAGMENT_UITEST_FAN_INVITE`
    /// with a person who has another notice too. Accept folds the fan and
    /// shows the chat; the fan, left up, hid it while another stayed.
    func testAnInviteAcceptedFromTheFanShowsItsPage() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"], let title = env["FRAGMENT_UITEST_FAN_INVITE"] else {
            throw XCTSkip("no dev stack or invite beside another notice named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY, FRAGMENT_UITEST_FAN_INVITE)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let stack = app.descendants(matching: .any)["noticesStack"], close = app.buttons["noticesClose"]
        XCTAssertTrue(stack.waitForExistence(timeout: 30), "the invite and another, stacked")
        stack.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.4)).tap()
        let invite = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", "notice:invite:"))
            .containing(NSPredicate(format: "label == %@", title)).firstMatch
        XCTAssertTrue(invite.buttons["Accept"].waitForExistence(timeout: 10), "fanned: the invite, with Accept")
        invite.buttons["Accept"].tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 20), "the fan folds")
        XCTAssertTrue(app.navigationBars[title].waitForExistence(timeout: 30), "and the chat its answer names shows")
        screenshot(app, "Invite accepted from the fan")
    }

    /// Notices that must be answered (FIN-458) show alone over the whole app,
    /// never in the band, the oldest first: an answer refused keeps it,
    /// saying why in the server's words; answered, the next; the last
    /// answered, the app as it was. No owner asks one yet: on a local fleet
    /// an invite to a `must-answer` fragment is one, and the dev stack
    /// staged two ahead (`FRAGMENT_UITEST_ASKED`, their fragments, oldest
    /// first); the test refuses its first answer, and the reads after its
    /// second (`downFor`).
    func testNoticesThatMustBeAnsweredShowAloneUntilAnswered() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["FRAGMENT_UITEST_SERVER"], let key = env["FRAGMENT_UITEST_KEY"], let secret = env["FRAGMENT_UITEST_SECRET"],
              case let names = (env["FRAGMENT_UITEST_ASKED"] ?? "").split(separator: ",").map(String.init), names.count == 2 else {
            throw XCTSkip("no dev stack or asked notices named (FRAGMENT_UITEST_SERVER, FRAGMENT_UITEST_KEY, FRAGMENT_UITEST_SECRET, FRAGMENT_UITEST_ASKED: two fragments)")
        }
        XCUIDevice.shared.appearance = .light
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-saved-account", server, "--ui-test-key", key]
        app.launch()
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }
        let asked = { (name: String) in app.descendants(matching: .any).matching(identifier: "mustAnswer:invite:\(name)").firstMatch }
        let (first, next) = (names[0], names[1])
        XCTAssertTrue(asked(first).waitForExistence(timeout: 30), "the oldest shows, over the whole app")
        XCTAssertTrue(asked(first).buttons["Accept"].exists && asked(first).buttons["Decline"].exists, "its words and its answers")
        XCTAssertFalse(app.descendants(matching: .any).matching(identifier: "notice:invite:\(first)").firstMatch.exists, "never in the band")
        screenshot(app, "Must answer, light")
        downFor(server, secret: secret, path: "/invites/answer", times: 1)
        asked(first).buttons["Accept"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "try again shortly")).firstMatch.waitForExistence(timeout: 20), "refused: why, in the server's words")
        XCTAssertTrue(asked(first).exists, "and it stays")
        // Decline goes through, and every read after it fails: the cover
        // says so, with Try again, which reads again and posts nothing
        downFor(server, secret: secret, path: "/invites/notices", times: 100)
        asked(first).buttons["Decline"].tap()
        XCTAssertTrue(asked(first).staticTexts["Couldn't refresh your computer"].waitForExistence(timeout: 20), "the read's failure, in the cover")
        XCTAssertTrue(asked(first).buttons["Decline"].exists, "the notice as last read, under it")
        screenshot(app, "Must answer, read failed")
        downFor(server, secret: secret, path: "/invites/notices", times: 0)
        asked(first).buttons["Try again"].tap()
        XCTAssertTrue(asked(next).waitForExistence(timeout: 30), "read again, without it: the next")
        XCUIDevice.shared.appearance = .dark
        _ = XCTWaiter.wait(for: [XCTestExpectation(description: "dark, drawn")], timeout: 2)
        screenshot(app, "Must answer, dark")
        asked(next).buttons["Decline"].tap()
        XCTAssertTrue(asked(next).waitForNonExistence(timeout: 30), "the last answered: the app as it was")
        XCUIDevice.shared.appearance = .light
    }

    /// The registry's next `times` calls to `path` refused, in its words
    /// (its `DownFor` lever, with the dev stack's test secret; 0 answers them
    /// again): set just before the tap, as the registry keeps it in memory,
    /// which it loses idle.
    private func downFor(_ server: String, secret: String, path: String, times: Int) {
        var request = URLRequest(url: URL(string: server)!.appending(path: "api/test/registry"))
        request.httpMethod = "POST"
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["downFor": ["path": path, "times": times]])
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.setValue(secret, forHTTPHeaderField: "x-fragment-test-secret")
        let set = expectation(description: "the registry's next \(times) calls to \(path) refused")
        URLSession.shared.dataTask(with: request) { _, response, _ in
            if (response as? HTTPURLResponse)?.statusCode == 200 { set.fulfill() }
        }.resume()
        wait(for: [set], timeout: 10)
    }
}

/// Flows against a real platform: this machine's `cargo xtask dev`, named by
/// `FRAGMENT_DEV_HOST` (`TEST_RUNNER_FRAGMENT_DEV_HOST=http://127.0.0.1:8790`
/// for `xcodebuild test`), its WorkOS fake beside it. Without one they skip.
/// The test signs a person in through the fake, makes their apps with that
/// browser session, as the web shell would, and approves the app's pairing
/// code at `/cli`, as the person would.
@MainActor
final class DevStackUITests: XCTestCase {
    private func screenshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = name; shot.lifetime = .keepAlways; add(shot)
    }

    /// An app's page keeps what it saved in the browser (localStorage) from
    /// one opening of it to the next, and across a relaunch, as it does in
    /// Safari, and a server-backed app's writes stick as well. A new key's
    /// approval, or disconnecting this iPhone, removes what pages kept.
    func testAnAppsPageKeepsItsStateAcrossSheetsUntilDisconnect() async throws {
        let platform = try await DevPlatform.start()
        let notes = try await platform.app(template: "blank", title: "Notes kept here", page: Self.notesPage)
        let todo = try await platform.app(template: "todo", title: "Sheet todo", page: nil)
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--pair-server", platform.base.absoluteString]
        app.launch()
        try await pair(app, platform)

        // a page that keeps its state in localStorage
        let note = "milk \(UUID().uuidString.prefix(6))"
        open(app, notes)
        let field = app.webViews.textFields["note"]
        XCTAssertTrue(field.waitForExistence(timeout: 20), "the notes page loads")
        field.tap(); field.typeText(note)
        app.webViews.buttons["Save"].tap()
        XCTAssertTrue(app.webViews.staticTexts[note].waitForExistence(timeout: 5), "the page saved the note")
        screenshot(app, "Notes saved")
        close(app, "Notes kept here", notes)
        open(app, notes)
        XCTAssertTrue(app.webViews.staticTexts["1 saved"].waitForExistence(timeout: 20), "reopened, the page still has its note")
        XCTAssertTrue(app.webViews.staticTexts[note].exists)
        screenshot(app, "Notes reopened")
        close(app, "Notes kept here", notes)

        // a page whose writes are the server's (the todo template's operations):
        // a todo the person added elsewhere, ticked on the page, still ticked
        let task = "eggs \(UUID().uuidString.prefix(6))"
        try await platform.call(todo, "add", ["text": task])
        open(app, todo)
        let box = app.webViews.checkBoxes.firstMatch.exists ? app.webViews.checkBoxes.firstMatch : app.webViews.switches.firstMatch
        XCTAssertTrue(app.webViews.staticTexts[task].waitForExistence(timeout: 20), "the todo page loads, its todo there")
        box.tap()
        XCTAssertTrue(app.webViews.staticTexts["finished \u{201C}\(task)\u{201D}"].waitForExistence(timeout: 10), "the server took the tick")
        close(app, "Sheet todo", todo)
        open(app, todo)
        XCTAssertTrue(app.webViews.staticTexts[task].waitForExistence(timeout: 20))
        XCTAssertTrue(app.webViews.staticTexts["finished \u{201C}\(task)\u{201D}"].waitForExistence(timeout: 10), "reopened, the tick is there")
        screenshot(app, "Todo reopened")
        close(app, "Sheet todo", todo)

        // relaunched, its account kept as an app's relaunch keeps it
        app.terminate()
        app.launchArguments.append("--ui-test-keep")
        app.launch()
        XCTAssertTrue(app.buttons["yourApps"].waitForExistence(timeout: 20), "relaunched, Home")
        open(app, notes)
        XCTAssertTrue(app.webViews.staticTexts["1 saved"].waitForExistence(timeout: 20), "relaunched, the page still has its note")
        XCTAssertTrue(app.webViews.staticTexts[note].exists)
        screenshot(app, "Notes after relaunch")
        close(app, "Notes kept here", notes)

        // a new key without a Disconnect (as after a key revoked on the web):
        // its approval clears what pages kept, whoever it names
        app.terminate()
        app.launchArguments.removeAll { $0 == "--ui-test-keep" }
        app.launch()
        try await pair(app, platform)
        open(app, notes)
        XCTAssertTrue(app.webViews.staticTexts["0 saved"].waitForExistence(timeout: 20), "a new key's pages start with nothing kept")
        XCTAssertFalse(app.webViews.staticTexts[note].exists)
        let again = app.webViews.textFields["note"]
        again.tap(); again.typeText("bread")
        app.webViews.buttons["Save"].tap()
        XCTAssertTrue(app.webViews.staticTexts["1 saved"].waitForExistence(timeout: 5))
        // a page that asks first (confirm) acts on the person's answer
        app.webViews.buttons["Clear all"].tap()
        let asked = app.alerts.firstMatch
        XCTAssertTrue(asked.waitForExistence(timeout: 5), "the page's confirm, as the app's alert")
        asked.buttons["Cancel"].tap()
        XCTAssertTrue(app.webViews.staticTexts["1 saved"].waitForExistence(timeout: 5), "Cancel keeps the note")
        app.webViews.buttons["Clear all"].tap()
        XCTAssertTrue(asked.waitForExistence(timeout: 5))
        asked.buttons["OK"].tap()
        XCTAssertTrue(app.webViews.staticTexts["0 saved"].waitForExistence(timeout: 5), "OK clears them")
        again.tap(); again.typeText("bread")
        app.webViews.buttons["Save"].tap()
        XCTAssertTrue(app.webViews.staticTexts["1 saved"].waitForExistence(timeout: 5))
        close(app, "Notes kept here", notes)

        // disconnect, then pair again as the same person: nothing kept
        app.navigationBars["Your Apps"].buttons.element(boundBy: 0).tap()
        XCTAssertTrue(app.buttons["sidebar"].waitForExistence(timeout: 5)); app.buttons["sidebar"].tap()
        let settings = app.buttons["sidebar-settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5)); settings.tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        let connection = app.buttons["accountConnection"]
        for _ in 0..<4 where !connection.isHittable { app.swipeUp() }
        XCTAssertTrue(connection.isHittable, "Account connection, at the end of Settings"); connection.tap()
        let disconnect = app.buttons["disconnectAccount"]
        XCTAssertTrue(disconnect.waitForExistence(timeout: 5)); disconnect.tap()
        try await pair(app, platform)
        open(app, notes)
        XCTAssertTrue(app.webViews.staticTexts["0 saved"].waitForExistence(timeout: 20), "after a disconnect, the page kept nothing")
        XCTAssertFalse(app.webViews.staticTexts["bread"].exists)
        screenshot(app, "Notes after disconnect")
    }

    /// Your Apps sorts and filters what it lists: by name, newest opened on
    /// this iPhone, whose it is, apps or brains, and the hidden and archived
    /// when asked for, each said so on its row.
    func testYourAppsSortsAndFilters() async throws {
        let platform = try await DevPlatform.start()
        let zebra = try await platform.app(template: "blank", title: "Zebra board", page: nil)
        let apple = try await platform.app(template: "todo", title: "Apple list", page: nil)
        let brain = try await platform.app(template: "brain", title: "Recipes brain", page: nil)
        let hidden = try await platform.app(template: "blank", title: "Quiet notes", page: nil)
        try await platform.put("api/fragments/\(hidden)/dock", ["dock": false])
        let archived = try await platform.app(template: "blank", title: "Old archive", page: nil)
        try await platform.put("api/fragments/\(archived)/archived", ["archived": true])
        // someone else's, shared with them to edit
        let friend = try await DevPlatform.start()
        let shared = try await friend.app(template: "todo", title: "Shared budget", page: nil)
        try await friend.invite(platform.email, to: shared, role: "editor")
        try await platform.accept(shared)

        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--pair-server", platform.base.absoluteString]
        app.launch()
        try await pair(app, platform)
        app.buttons["yourApps"].tap()
        XCTAssertTrue(app.navigationBars["Your Apps"].waitForExistence(timeout: 10))
        let row = { (name: String) in app.buttons["app-\(name)"] }
        XCTAssertTrue(row(shared).waitForExistence(timeout: 20), "theirs and shared with them, together")
        for name in [zebra, apple, brain] { XCTAssertTrue(row(name).exists, "\(name) is listed") }
        XCTAssertFalse(row(hidden).exists, "hidden from the dock: not listed")
        XCTAssertFalse(row(archived).exists, "archived: not listed")
        // one row at most: Sort and Filter shares the bar's row with +, and
        // the list starts under the bar, nothing between
        let bar = app.navigationBars["Your Apps"].frame, menu = app.buttons["appsListing"].frame
        XCTAssertTrue(menu.minY >= bar.minY && menu.maxY <= bar.maxY, "Sort and Filter, in the bar's row: \(menu) in \(bar)")
        let top = [zebra, apple, brain, shared].map { row($0).frame }.min { $0.minY < $1.minY }!
        XCTAssertLessThan(top.minY - bar.maxY, top.height, "the first row right under the bar: \(top), bar \(bar)")
        screenshot(app, "Your Apps")

        choose(app, "Name", shot: "Sort and Filter menu")
        let byName = [apple, brain, shared, zebra].map { row($0).frame.minY }
        XCTAssertEqual(byName, byName.sorted(), "by name: Apple, Recipes, Shared, Zebra")
        screenshot(app, "Sorted by name")

        choose(app, "Owner", "Shared with Me", shot: "Owner menu")
        XCTAssertTrue(row(shared).waitForExistence(timeout: 5))
        XCTAssertFalse(row(zebra).exists, "theirs: not shared with them")
        choose(app, "Access", "Can View")
        XCTAssertTrue(app.buttons["resetAppsFilters"].waitForExistence(timeout: 5), "none they can only view: Reset Filters")
        screenshot(app, "None they can only view")
        app.buttons["resetAppsFilters"].tap()
        XCTAssertTrue(row(zebra).waitForExistence(timeout: 5), "reset: every one again")

        choose(app, "Kind", "Brains")
        XCTAssertTrue(row(brain).waitForExistence(timeout: 5))
        XCTAssertFalse(row(apple).exists, "brains alone")
        screenshot(app, "Brains")
        choose(app, "Reset Filters")

        choose(app, "Show Hidden")
        choose(app, "Show Archived")
        XCTAssertTrue(row(hidden).waitForExistence(timeout: 5) && row(archived).exists, "hidden and archived, asked for")
        XCTAssertTrue(row(hidden).label.contains("Hidden") && row(archived).label.contains("Archived"), "each said so: \(row(hidden).label); \(row(archived).label)")
        screenshot(app, "Hidden and archived shown")
        choose(app, "Reset Filters")

        // opened on this iPhone, it heads Recently Opened
        row(zebra).tap()
        close(app, "Zebra board", zebra)
        choose(app, "Recently Opened")
        XCTAssertLessThan(row(zebra).frame.minY, row(apple).frame.minY, "the one opened first")
        screenshot(app, "Recently opened")
    }

    /// Picks `items` in turn from Your Apps' sort and filter menu (a
    /// filter's own menu, then its choice), `shot` taken of the menu open
    /// before its last choice.
    private func choose(_ app: XCUIApplication, _ items: String..., shot: String? = nil) {
        let menu = app.buttons["appsListing"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5), "Sort and Filter")
        menu.tap()
        for (i, item) in items.enumerated() {
            let button = app.buttons[item].firstMatch
            XCTAssertTrue(button.waitForExistence(timeout: 5), "\(item), in the menu")
            if let shot, i == items.count - 1 { screenshot(app, shot) }
            button.tap()
        }
    }

    /// A page's link to another app opens it only once its person says so,
    /// in the app's own question naming the app and the address: a tapped
    /// link asks, and so does a page's script clicking its own link with no
    /// tap (WebKit reports that click as a tap). Cancel opens nothing; Open
    /// hands it to its app, here Messages, which the simulator has.
    func testAnAppsPageAsksBeforeOpeningAnotherApp() async throws {
        let platform = try await DevPlatform.start()
        let shop = try await platform.app(template: "blank", title: "Corner shop", page: Self.shopPage)
        let pushy = try await platform.app(template: "blank", title: "Pushy shop", page: Self.pushyPage)
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--pair-server", platform.base.absoluteString]
        app.launch()
        try await pair(app, platform)

        open(app, shop)
        let link = app.webViews.links["Text the shop"]
        XCTAssertTrue(link.waitForExistence(timeout: 20), "the shop's page loads")
        link.tap()
        let asked = app.alerts["Open in your messaging app?"]
        XCTAssertTrue(asked.waitForExistence(timeout: 5), "a tapped sms: link asks first")
        XCTAssertTrue(asked.staticTexts["sms:+15555550100"].exists, "showing where it goes")
        screenshot(app, "Open in your messaging app, tapped")
        asked.buttons["Cancel"].tap()
        XCTAssertTrue(asked.waitForNonExistence(timeout: 5))
        XCTAssertTrue(link.exists, "Cancel stays on the page")
        link.tap()
        XCTAssertTrue(asked.waitForExistence(timeout: 5))
        asked.buttons["Open"].tap()
        let messages = XCUIApplication(bundleIdentifier: "com.apple.MobileSMS")
        XCTAssertTrue(messages.wait(for: .runningForeground, timeout: 15), "Open hands it to Messages")
        app.activate()
        close(app, "Corner shop", shop)

        // no tap: the page's own script clicks its link as it loads
        open(app, pushy)
        let pushed = app.alerts["Open in your phone app?"]
        XCTAssertTrue(pushed.waitForExistence(timeout: 20), "a script's click is asked, as a tap is")
        XCTAssertTrue(pushed.staticTexts["tel:+15555550123"].exists)
        screenshot(app, "Open in your phone app, a script's click")
        pushed.buttons["Cancel"].tap()
        XCTAssertTrue(pushed.waitForNonExistence(timeout: 5))
        XCTAssertTrue(app.webViews.staticTexts["Pushy shop"].exists, "Cancel stays on the page")
    }

    /// Connect, its code approved at `/cli` by the person, then Home.
    private func pair(_ app: XCUIApplication, _ platform: DevPlatform) async throws {
        let connect = app.buttons["pairAccount"].firstMatch
        XCTAssertTrue(connect.waitForExistence(timeout: 10))
        // after a disconnect from Settings, its sheet and Home both show Connect,
        // one code; a tap as the sheet goes away is tapped again
        let code = app.staticTexts["pairingCode"].firstMatch
        for _ in 0..<3 where !code.exists { connect.tap(); _ = code.waitForExistence(timeout: 8) }
        XCTAssertTrue(code.exists, "a pairing code")
        try await platform.approve(code: code.label)
        XCTAssertTrue(app.textViews["composer"].waitForExistence(timeout: 20), "approved, Home")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10), "Home settles, its keyboard up")
    }

    private func open(_ app: XCUIApplication, _ name: String) {
        if !app.navigationBars["Your Apps"].exists {
            app.buttons["yourApps"].tap()
            XCTAssertTrue(app.navigationBars["Your Apps"].waitForExistence(timeout: 10), "Your Apps")
        }
        let row = app.buttons["app-\(name)"]
        XCTAssertTrue(row.waitForExistence(timeout: 20), "\(name) is in Your Apps"); row.tap()
    }

    /// Swipes its sheet away, back to Your Apps: dragged by its title bar
    /// down off the screen, as a person dismisses it.
    private func close(_ app: XCUIApplication, _ title: String, _ name: String) {
        let bar = app.navigationBars[title]
        XCTAssertTrue(bar.waitForExistence(timeout: 5))
        bar.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
            .press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.98)))
        XCTAssertTrue(app.buttons["app-\(name)"].waitForExistence(timeout: 10), "it closed")
        XCTAssertTrue(app.webViews.firstMatch.waitForNonExistence(timeout: 10))
    }

    /// A page with a link to text a phone number.
    static let shopPage = """
    <!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Corner shop</title>
    <style>body{font:17px -apple-system,system-ui,sans-serif;margin:24px}a{display:inline-block;padding:12px 0}</style></head><body>
    <h1>Corner shop</h1><p>Open till late.</p><p><a href="sms:+15555550100">Text the shop</a></p>
    </body></html>
    """
    /// A page whose script clicks its own call link a moment after it loads, no tap at all.
    static let pushyPage = """
    <!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Pushy shop</title>
    <style>body{font:17px -apple-system,system-ui,sans-serif;margin:24px}</style></head><body>
    <h1>Pushy shop</h1><p><a id="call" href="tel:+15555550123">Call us</a></p>
    <script>setTimeout(() => document.getElementById("call").click(), 1500)</script>
    </body></html>
    """

    /// A page that keeps its notes in localStorage, as many agents' apps do.
    static let notesPage = """
    <!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Notes kept here</title>
    <style>body{font:17px -apple-system,system-ui,sans-serif;margin:24px}input,button{font:inherit;padding:8px}</style></head><body>
    <form id="f"><input id="t" aria-label="note" placeholder="A note"><button>Save</button></form>
    <button id="clear" type="button">Clear all</button>
    <p id="count">0 saved</p><ul id="list"></ul>
    <script>
    const load = () => JSON.parse(localStorage.getItem("notes") || "[]");
    function draw() {
      document.getElementById("count").textContent = load().length + " saved";
      document.getElementById("list").replaceChildren(...load().map(n => Object.assign(document.createElement("li"), { textContent: n })));
    }
    document.getElementById("f").onsubmit = (e) => {
      e.preventDefault();
      const t = document.getElementById("t").value.trim();
      if (t) { localStorage.setItem("notes", JSON.stringify([...load(), t])); document.getElementById("t").value = ""; draw(); }
    };
    document.getElementById("clear").onclick = () => { if (confirm("Clear all notes?")) { localStorage.removeItem("notes"); draw(); } };
    draw();
    </script></body></html>
    """
}

/// The dev stack, as a person's browser reaches it: signed in through its
/// WorkOS fake (`/auth/login`), the shell's calls on that session, and
/// `/cli`'s forms (docs/ios.md, Connect an account).
private struct DevPlatform {
    let base: URL
    let email: String
    let session: String
    private static let http: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        c.httpShouldSetCookies = false; c.httpCookieAcceptPolicy = .never
        return URLSession(configuration: c, delegate: NoRedirects(), delegateQueue: nil)
    }()

    /// The dev stack `FRAGMENT_DEV_HOST` names, a new person signed in
    /// there: nothing anyone kept before is theirs.
    static func start() async throws -> DevPlatform {
        guard let host = ProcessInfo.processInfo.environment["FRAGMENT_DEV_HOST"], let base = URL(string: host) else {
            throw XCTSkip("no dev stack named (FRAGMENT_DEV_HOST)")
        }
        let email = "ios-sheet-\(UUID().uuidString.prefix(8).lowercased())@dev.test"
        return DevPlatform(base: base, email: email, session: try await signIn(base: base, email: email))
    }

    private static func signIn(base: URL, email: String) async throws -> String {
        var login = URLComponents(url: base.appending(path: "auth/login"), resolvingAgainstBaseURL: false)!
        login.queryItems = [URLQueryItem(name: "return", value: "/"), URLQueryItem(name: "login_hint", value: email)]
        let (_, start) = try await get(login.url!)
        let bound = try cookie("fragment_login", start)
        let (_, fake) = try await get(URL(string: try header("location", start))!)
        let (_, done) = try await get(URL(string: try header("location", fake))!, cookie: bound)
        return String(try cookie("fragment_session", done).dropFirst("fragment_session=".count))
    }

    /// A fragment of theirs from `template`, titled, its page `page` if
    /// given, deployed: its name.
    func app(template: String, title: String, page: String?) async throws -> String {
        let made = try await shell("api/fragments", ["label": "sheet", "template": template, "title": title, "visibility": "members"])
        guard let name = made["name"] as? String else { throw URLError(.badServerResponse) }
        if let page {
            _ = try await shell("api/f/\(name)/files", ["files": [["path": "site/index.html", "text": page]]])
            _ = try await shell("api/f/\(name)/deploy", [:])
        }
        return name
    }

    /// Their own view of one of theirs (`PUT /api/fragments/{name}/dock`, `…/archived`).
    func put(_ path: String, _ body: [String: Any]) async throws {
        _ = try await shell(path, body, method: "PUT")
    }

    /// `email` invited to one of theirs (`POST /api/f/{name}/invites`).
    func invite(_ email: String, to name: String, role: String) async throws {
        _ = try await shell("api/f/\(name)/invites", ["email": email, "role": role])
    }

    /// Their invite to `name` accepted (`POST /api/invites/{fragment}/accept`).
    func accept(_ name: String) async throws {
        _ = try await shell("api/invites/\(name)/accept", [:])
    }

    /// One of `name`'s operations, called as the person (`POST /api/f/{name}/ops/{op}`).
    func call(_ name: String, _ op: String, _ input: [String: String]) async throws {
        _ = try await shell("api/f/\(name)/ops/\(op)", ["id": UUID().uuidString, "input": input])
    }

    /// Types `code` at `/cli` and approves the key it names.
    func approve(code: String) async throws {
        let kept = code.replacingOccurrences(of: "-", with: "").uppercased()
        try await form("cli", ["form": token("cli"), "code": code])
        try await form("cli/approve", ["form": token("cli-approve:\(kept)"), "code": kept])
    }

    /// A form token as `/cli`'s page holds one (`fragment_core::form`),
    /// dated past its armed delay.
    private func token(_ purpose: String) -> String {
        let at = Int64(Date().timeIntervalSince1970 * 1000) - 5000
        let mac = HMAC<SHA256>.authenticationCode(for: Data("fragment-form/1\n\(purpose.utf8.count)\n\(purpose)\n\(at)".utf8), using: SymmetricKey(data: Data(session.utf8)))
        return "\(at)." + mac.map { String(format: "%02x", $0) }.joined()
    }

    private func form(_ path: String, _ fields: [String: String]) async throws {
        var body = URLComponents(); body.queryItems = fields.map { URLQueryItem(name: $0.key, value: $0.value) }
        var request = URLRequest(url: base.appending(path: path))
        request.httpMethod = "POST"
        request.httpBody = Data((body.percentEncodedQuery ?? "").replacingOccurrences(of: "+", with: "%2B").utf8)
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "content-type")
        request.setValue("fragment_session=\(session)", forHTTPHeaderField: "cookie")
        request.setValue(Self.origin(base), forHTTPHeaderField: "origin")
        let (_, response) = try await Self.http.http(request)
        guard response.statusCode == 200 else { throw URLError(.userAuthenticationRequired, userInfo: [NSLocalizedDescriptionKey: "POST /\(path): \(response.statusCode)"]) }
    }

    /// One of the shell's own calls on the person's session.
    private func shell(_ path: String, _ body: [String: Any], method: String = "POST") async throws -> [String: Any] {
        var request = URLRequest(url: base.appending(path: path))
        request.httpMethod = method
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        for (name, value) in ["content-type": "application/json", "cookie": "fragment_session=\(session)", "x-fragment-shell": "1",
                              "sec-fetch-site": "same-origin", "origin": Self.origin(base)] { request.setValue(value, forHTTPHeaderField: name) }
        let (data, response) = try await Self.http.http(request)
        guard (200..<300).contains(response.statusCode) else {
            throw URLError(.badServerResponse, userInfo: [NSLocalizedDescriptionKey: "\(method) /\(path): \(response.statusCode) \(String(decoding: data, as: UTF8.self))"])
        }
        return (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    private static func origin(_ url: URL) -> String { "\(url.scheme!)://\(url.host!)" + (url.port.map { ":\($0)" } ?? "") }

    private static func get(_ url: URL, cookie: String? = nil) async throws -> (Data, HTTPURLResponse) {
        var request = URLRequest(url: url)
        if let cookie { request.setValue(cookie, forHTTPHeaderField: "cookie") }
        let (data, response) = try await http.http(request)
        return (data, response)
    }

    private static func header(_ name: String, _ response: HTTPURLResponse) throws -> String {
        guard let value = response.value(forHTTPHeaderField: name) else { throw URLError(.badServerResponse, userInfo: [NSLocalizedDescriptionKey: "no \(name) (\(response.statusCode))"]) }
        return value
    }

    /// `name=value` of a cookie `response` sets.
    private static func cookie(_ name: String, _ response: HTTPURLResponse) throws -> String {
        let all = HTTPCookie.cookies(withResponseHeaderFields: response.allHeaderFields as? [String: String] ?? [:], for: response.url!)
        guard let found = all.first(where: { $0.name == name }) else { throw URLError(.badServerResponse, userInfo: [NSLocalizedDescriptionKey: "no \(name) cookie (\(response.statusCode))"]) }
        return "\(name)=\(found.value)"
    }
}

private final class NoRedirects: NSObject, URLSessionTaskDelegate, Sendable {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest) async -> URLRequest? { nil }
}

private extension URLSession {
    func http(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        let (data, response) = try await data(for: request, delegate: nil)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        return (data, http)
    }
}
