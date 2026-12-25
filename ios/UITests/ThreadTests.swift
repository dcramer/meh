import XCTest

@MainActor
final class ThreadTests: PhoneTests {
    func testAThreadRunsOnTheDeviceYouPick() {
        let phone = Phone(paired: true)
        phone.startThread(in: "calc")
        phone.tap("Project")
        phone.shoot("menu")
        phone.choice("Device").tap()
        phone.choice("studio")
        phone.shoot("devices")
        phone.pick("studio")
        phone.see(phone.named("Notice"), "that it clones calc there first")
        phone.shoot("device-picked")
        phone.send("quick: say where you are")
        phone.see(phone.page(saying: "say where you are"), "the thread it started")
        phone.see(phone.text(saying: "studio"), "the device it runs on")
        phone.shoot("started-on-studio")
    }

    func testAModelIsPickedForANewThreadAndForOneThatRuns() {
        let phone = Phone(paired: true)
        phone.tap("New thread")
        tabStaysInTheMenu(phone, opened: "Project", with: "Model")
        phone.tap("Project")
        phone.choice("Model").tap()
        phone.choice("More models")
        phone.shoot("models")
        phone.pick("Sonnet 5.5", closing: false)
        phone.pick("Extra high", in: "Model", "Effort")
        let picked = NSPredicate(format: "identifier == 'Project' AND label CONTAINS 'Sonnet 5.5, extra high effort'")
        phone.see(phone.app.buttons.matching(picked).firstMatch, "the model and the effort you picked")
        phone.shoot("model-picked")
        phone.send("quick: say which model you are")
        phone.see(phone.page(saying: "say which model"), "the thread it started")
        phone.see(phone.page(saying: "how it's done now"), "the answer")
        phone.gone(phone.named("Stop"), "Stop, once the agent finished")
        tabStaysInTheMenu(phone, opened: "More", with: "Archive")
        phone.tap("More")
        phone.tap("Model")
        phone.choice("Effort")
        XCTAssertFalse(phone.named("Profile").exists, "a thread stays with its profile")
        phone.shoot("thread-model")
        phone.choice("Effort").tap()
        phone.choice("Low")
        phone.app.typeKey(".", modifierFlags: .command)
        phone.choice("Effort")
        phone.pick("Opus 5.5", closing: false)
        let its = NSPredicate(format: "identifier == 'Model' AND label CONTAINS 'Opus 5.5'")
        phone.see(phone.app.buttons.matching(its).firstMatch, "the menu, with the model you picked")
        phone.shoot("thread-menu-model")
        phone.closeTheMenu()
        phone.see(phone.page(saying: "Switched to Opus 5.5, extra high effort."), "that it switched")
        phone.shoot("model-switched")
    }

    private func tabStaysInTheMenu(_ phone: Phone, opened button: String, with row: String) {
        guard XCUIDevice.shared.hinge == nil else { return }
        let message = phone.named("Message")
        message.tap()
        phone.tap(button)
        phone.choice(row)
        phone.app.typeKey("\t", modifierFlags: [])
        phone.app.typeKey("a", modifierFlags: [])
        phone.app.typeKey(".", modifierFlags: .command)
        phone.menuCloses("with a key")
        phone.app.typeKey("b", modifierFlags: [])
        Phone.comes("the message box never had the keys back, with only what you typed there") {
            (message.value as? String)?.lowercased() == "b"
        }
        phone.clear()
    }

    func testAProfileBringsItsOwnModel() {
        let phone = Phone(paired: true, mock: "typical")
        phone.tap("New thread")
        let place = phone.see(phone.named("Project"), "where it starts")
        XCTAssertTrue(place.label.contains("Claude Pro"), place.label)
        place.tap()
        phone.choice("Profile").tap()
        phone.choice("Work Codex")
        phone.shoot("profiles")
        phone.choice("Back").tap()
        phone.pick("Work Codex", in: "Profile", closing: false)
        phone.choice("Model")
        phone.closeTheMenu()
        let picked = NSPredicate(format: "identifier == 'Project' AND label CONTAINS 'Codex Pro'")
        phone.see(phone.app.buttons.matching(picked).firstMatch, "the other profile's own model")
        phone.shoot("profile-picked")

        phone.showSidebar()
        phone.openThread("Speed up invoice export queries")
        phone.see(phone.named("Usage"), "what's left, above the message box")
        phone.shoot("little-left")
        phone.tap("More")
        let usage = phone.choice("Usage")
        XCTAssertTrue(usage.label.contains("9% left"), usage.label)
        phone.shoot("thread-menu")
        usage.tap()
        phone.choice("Work Claude")
        phone.see(phone.text(saying: "Other profiles"), "the others, in the menu")
        phone.shoot("thread-menu-usage")
        phone.choice("Back").tap()
        phone.choice("Model")
        phone.closeTheMenu()
        phone.tap("Usage")
        let others = phone.shown(phone.text(saying: "Other profiles"), "the profile's limits")
        phone.see(phone.text(saying: "9% left"), "what's left of it")
        phone.see(phone.named("Work Claude"), "another profile")
        phone.allRests()
        phone.shoot("limits")
        let bottom = phone.app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.99))
        others.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).press(forDuration: 0.05, thenDragTo: bottom)
        phone.gone(others, "the limits, once swiped away")
        phone.tap("Usage")
        phone.shown(others, "the limits, from the line")
    }

    func testAProjectYouLookForGetsTheNewThread() {
        let phone = Phone(paired: true, mock: "typical")
        let lookFor = { (project: String) in
            phone.showSidebar()
            phone.tap("Jump to anything")
            phone.shown(phone.app.textFields["Jump to anything"], "the field").typeText(project)
            phone.shown(phone.row("New thread in \(project)"), "the project it found").tap()
            phone.startsIn(project)
        }
        lookFor("acme-web")
        lookFor("acme-api")
        phone.tap("Project")
        phone.pick("calc", in: "Project")
        phone.startsIn("calc")
        lookFor("acme-api")
        phone.shoot("project-looked-for")
    }

    func testOfManyDevicesTheMenuShowsFiveAndAScreenHasThemAll() {
        let phone = Phone(paired: true, mock: "crowd")
        phone.tap("New thread")
        phone.tap("Project")
        phone.choice("Device").tap()
        let all = phone.choice("All devices")
        let (head, end) = (phone.choice("Back").frame, all.frame)
        let card = CGRect(x: end.minX, y: head.maxY, width: end.width, height: end.minY - head.maxY)
        let rows = phone.app.buttons.allElementsBoundByIndex.filter { $0.isHittable && card.contains($0.frame) }
        XCTAssertEqual(rows.count, 5, "\(rows.map(\.identifier))")
        phone.shoot("many-devices")
        all.tap()
        let search = phone.shown(phone.app.textFields["Search devices"], "the search")
        XCTAssertFalse(phone.keyboard.exists, "the keyboard waits until you tap the search")
        phone.shoot("all-devices")
        let back = phone.choice("Back").frame
        if XCUIDevice.shared.hinge != nil {
            XCTAssertEqual(phone.window.maxY - back.maxY, 16, accuracy: 0.5, "the full screen ends off a Duo's bottom line")
        }
        phone.choice("Back").tap()
        phone.choice("All devices").tap()
        phone.shown(search, "the search").tap()
        phone.shown(phone.keyboard, "the keyboard, once you tap the search")
        search.typeText("stu")
        Phone.comes("the search never found only studio") {
            let found = phone.app.buttons.allElementsBoundByIndex.filter { $0.isHittable && $0.frame.maxY < search.frame.minY && $0.frame.minX >= back.minX }
            return found.map(\.identifier) == ["studio"]
        }
        phone.shoot("all-devices-search")
        phone.pick("studio")
        let picked = NSPredicate(format: "identifier == 'Project' AND label CONTAINS ', studio,'")
        phone.see(phone.app.buttons.matching(picked).firstMatch, "the device you picked, on the page")
        XCTAssertFalse(search.isHittable, "picking left the full screen open")
    }

    func testHoldingAMessageCopiesAllOfIt() {
        let phone = Phone(paired: true)
        let message = "quick: say why the sky is blue"
        phone.tap("New thread")
        phone.send(message)
        phone.see(phone.app.webViews.staticTexts[message].firstMatch, "the message").press(forDuration: 1)
        let copy = phone.see(phone.app.menuItems["Copy message"].firstMatch, "what holding it offers")
        phone.shoot("message-held")
        copy.tap()
        let composer = phone.see(phone.named("Message"), "the composer")
        composer.tap()
        composer.press(forDuration: 1.2)
        phone.see(phone.app.menuItems["Paste"], "Paste, in the menu").tap()
        phone.says(message, "the whole message isn't copied")
    }

    func testAKeyIsGivenWithTheKeyboardUp() {
        let phone = Phone(paired: true)
        phone.start("secret")
        let field = phone.shown(phone.app.webViews.secureTextFields["STRIPE_TEST_KEY"].firstMatch, "the masked field")
        field.tap()
        let keyboard = phone.shown(phone.keyboard, "the keyboard, once you tap the field")
        field.typeText("made-up-value")
        let give = phone.shown(phone.app.webViews.buttons["Give it"].firstMatch, "Give it, above the keyboard")
        XCTAssertTrue(give.isEnabled, "Give it waits for a value")
        XCTAssertTrue(field.isHittable, "the field is out of sight while you type")
        XCTAssertLessThanOrEqual(field.frame.maxY, keyboard.frame.minY, "the keyboard covers the field")
        XCTAssertLessThanOrEqual(give.frame.maxY, keyboard.frame.minY, "the keyboard covers Give it")
        phone.shoot("key-typed")
        give.tap()
        let given = NSPredicate(format: "label CONTAINS 'You gave Claude STRIPE_TEST_KEY'")
        let line = phone.shown(phone.app.webViews.buttons.matching(given).firstMatch, "that you gave it")
        let offer = Phone.system.buttons["Not Now"]
        XCTAssertFalse(Phone.mayCome(offer) || phone.app.buttons["Not Now"].exists, "iOS offers to save the key as a password")
        phone.shoot("key-given")
        line.tap()
        phone.see(phone.page(saying: "or until this thread is archived"), "until when it's kept")
        phone.shown(phone.app.webViews.buttons["Copy"].firstMatch, "the button that copies its path")
        phone.shoot("key-given-opened")
    }

    func testAQueuedMessageIsEditedWithTheKeyboardUp() {
        let phone = Phone(paired: true)
        phone.start("slow: port calc to Go")
        phone.send("Then run its tests.")
        phone.send("And update the changelog.")
        let line = phone.shown(phone.page(saying: "2 queued"), "the queue's line")
        phone.named("Conversation").swipeDown(velocity: .slow)
        let keyboard = phone.app.keyboards.firstMatch
        phone.gone(keyboard, "the composer's keyboard")
        line.tap()
        let sends = NSPredicate(format: "label IN {'Send all now', 'Send now'}")
        let send = phone.shown(phone.app.webViews.buttons.matching(sends).firstMatch, "the open queue")
        phone.app.webViews.buttons["Edit"].firstMatch.tap()
        phone.shown(keyboard, "the keyboard, once you tap Edit")
        phone.app.typeText(" All of them.")
        phone.shoot("queued-edited")
        let field = phone.app.webViews.textViews.firstMatch
        let save = phone.app.webViews.buttons["Save"].firstMatch
        let page = phone.named("Conversation").frame
        let composer = phone.named("Message").frame
        for (part, what) in [(field, "the field"), (save, "Save"), (send, "what sends the queue")] {
            XCTAssertTrue(part.isHittable, "\(what) is out of sight while you type")
            XCTAssertGreaterThanOrEqual(part.frame.minY, page.minY, "\(what) is above the page")
            XCTAssertLessThanOrEqual(part.frame.maxY, composer.minY, "the message box covers \(what)")
        }
        save.tap()
        phone.gone(field, "the field, once saved")
        phone.see(phone.page(saying: "Then run its tests. All of them."), "the message as you changed it")
        phone.gone(keyboard, "the keyboard, once saved")
        phone.shoot("queued-saved")
    }

    func testALinkedFileOpensOrIsSaved() {
        let phone = Phone(paired: true, mock: "typical")
        let file = { (name: String) in
            phone.app.webViews.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", name)).firstMatch
        }
        phone.openThread("Fix the session timeout banner")
        let build = phone.shown(file("mehd-linux-x64"), "the files another thread sent")
        build.tap()
        let stop = phone.see(phone.named("Stop saving mehd-linux-x64"), "that it downloads")
        phone.see(phone.text(saying: " of 93 MB"), "how far it is")
        phone.shoot("saving")
        stop.tap()
        phone.gone(stop, "the download, once stopped")
        file("notes.md").tap()
        let save = phone.shown(phone.named("Save notes.md"), "the file in the panel")
        phone.see(phone.text(saying: "The binary has the new timer"), "what the file says")
        phone.shoot("file")
        save.tap()
        let cancel = phone.rests(phone.app.buttons["Cancel"].firstMatch, "Cancel, in the system's save sheet")
        phone.shoot("save-sheet")
        cancel.tap()
        phone.gone(cancel, "the save sheet")
        phone.closePanel()
        phone.shown(file("banner.jpg"), "the thread, once the panel is closed").tap()
        phone.shown(phone.named("Save banner.jpg"), "the picture in the panel")
        phone.shown(phone.app.scrollViews.images.firstMatch, "the picture")
        phone.shoot("picture")
    }

    func testSwipingBackFromAFileLeadsToWhereYouCameFromThenTheList() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "a closed Duo sends the first page back")
        let phone = Phone(paired: true)
        try XCTSkipIf(phone.hasColumns, "beside a thread, the panel isn't at the edge")
        phone.start("links")
        let link = phone.shown(phone.app.webViews.links["bare"].firstMatch, "a link to a file")
        let (save, beside) = (phone.named("Save refresh.rs"), phone.named("short.rs"))
        let (back, list) = (phone.named("Back"), phone.named("Changes"))
        phone.tap("Overview")
        phone.tap("Files")
        phone.tap("src")
        phone.shown(beside, "the folder")
        phone.tap("refresh.rs")
        phone.shown(save, "the file")
        phone.shoot("file-in-folder")
        phone.swipeBack()
        phone.shown(beside, "the folder, one swipe back")
        phone.shoot("back-in-folder")
        phone.swipeBack()
        phone.shown(phone.named("src"), "all files, two swipes back")
        phone.swipeBack()
        phone.shown(list, "the list, three swipes back")
        XCTAssertFalse(back.exists, "a page was pushed twice")
        phone.shoot("back-at-the-list")
        phone.tap("Close panel")

        phone.shown(link, "the link, once the panel is closed").tap()
        phone.shown(save, "the linked file")
        phone.shoot("linked-file")
        phone.swipeBack()
        phone.shown(list, "the list, back from a link")
        XCTAssertFalse(back.exists, "a page was pushed twice")
        phone.shoot("back-at-the-list-from-a-link")
    }

    func testWhatItShowedOpensFromTheListAndIsFoundInAll() {
        let phone = Phone(paired: true, mock: "typical")
        phone.openThread("Renew sessions before they end")
        phone.tap("Overview")
        phone.shoot("overview")
        phone.tap("How a session is renewed")
        phone.shown(phone.drawing(saying: "Carry on, signed in"), "the drawing itself, not its HTML")
        phone.shoot("drawing")
        phone.back()
        phone.tap("All 21")
        let search = phone.shown(phone.app.textFields["Search 21"].firstMatch, "the search")
        phone.shoot("everything")
        search.tap()
        search.typeText("ended")
        phone.gone(phone.named("login-after.png"), "what doesn't match")
        phone.tap("Sessions that ended early")
        phone.shown(phone.drawing(saying: "Signed out"), "the table")
        phone.back()
        phone.shown(phone.named("Sessions that ended early"), "what you had found")
        phone.back()
        phone.tap("Changes")
        phone.tap("Open a pull request")
        phone.gone(phone.named("Open a pull request"), "the button, once there's a pull request")
        phone.shoot("changes-with-a-pull-request")
    }

    func testAThreadIsRenamedPinnedAndArchived() {
        let phone = Phone(paired: true)
        phone.openThread("Deploy the docs")
        phone.tap("More")
        phone.see(phone.named("Archive"), "the thread's menu")
        phone.shoot("more")
        phone.tap("Rename")
        let title = phone.see(phone.app.alerts.textFields.firstMatch, "the title")
        title.typeText(" again")
        phone.shoot("rename")
        phone.app.alerts.buttons["Rename"].tap()
        phone.see(phone.text(saying: "Deploy the docs again"), "its new title")
        phone.tap("More")
        phone.tap("Mark as unread")
        phone.gone(phone.named("Mark as unread"), "the menu")
        phone.showSidebar()
        let unread = NSPredicate(format: "identifier == 'Deploy the docs again' AND label CONTAINS 'unread'")
        let itsUnreadRow = phone.app.buttons.matching(unread).firstMatch
        phone.see(itsUnreadRow, "its row, unread though it was open").press(forDuration: 1)
        phone.see(phone.named("Mark as read"), "the row's menu, when it's unread")
        phone.shoot("row-menu-unread")
        phone.tap("Mark as read")
        phone.gone(itsUnreadRow, "that it's unread")
        phone.see(phone.row("Deploy the docs again"), "its row").press(forDuration: 1)
        phone.see(phone.named("Mark as unread"), "the row's menu, when it's read")
        phone.see(phone.named("Archive"), "Archive, which doesn't ask")
        phone.shoot("row-menu")
        phone.tap("Pin")
        phone.gone(phone.named("Pin"), "the menu")
        phone.see(phone.row("Deploy the docs again"), "its row, pinned").press(forDuration: 1)
        phone.see(phone.named("Unpin"), "that it's pinned")
        phone.tap("Archive")
        phone.gone(phone.row("Deploy the docs again"), "the archived row")
        if XCUIDevice.shared.hinge == nil {
            let newThread = NSPredicate(format: "identifier == 'New thread' AND selected == true")
            phone.see(phone.app.buttons.matching(newThread).firstMatch, "New thread, behind the list")
        } else {
            phone.see(phone.named("Project"), "a new thread, behind the list")
        }
        phone.shoot("archived")
        XCTAssertTrue(phone.named("Settings").isHittable, "archiving the open thread closed the list")
    }

    func testAMenuTakesATapWhileThreadsWork() {
        let starts = Phone(paired: true)
        starts.start("busy: explain calc")
        starts.app.terminate()
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        for name in ["Pin", "Unpin"] {
            phone.tap("More")
            phone.tap(name)
            phone.leaves(phone.named(name), "the menu, once it's told to \(name),")
        }
        phone.showSidebar()
        phone.see(phone.row("Busy: explain calc"), "the row of what works").press(forDuration: 1)
        phone.tap("Stop")
        phone.leaves(phone.named("Stop"), "its menu, once it's told to stop,")
    }

    func testArchivingWhatRunsAsksFirst() {
        let phone = Phone(paired: true)
        phone.start("slow: port calc to Go")
        phone.tap("More")
        phone.see(phone.named("Archive…"), "that archiving asks")
        phone.shoot("more-running")
        phone.tap("Archive…")
        let asks = phone.see(phone.app.alerts.firstMatch, "what archiving stops")
        phone.shoot("archiving-asks")
        asks.buttons["Cancel"].tap()
        phone.see(phone.named("More"), "the thread, which stays")
        phone.tap("More")
        phone.tap("Archive…")
        phone.see(asks.buttons["Stop and archive"], "the button that archives it").tap()
        phone.see(phone.named("Project"), "New thread, once the open one is archived")
        phone.shoot("archived-from-more")
    }

    func testAccountsAreOnlyOfTheDeviceYouChose() {
        let phone = Phone(paired: true, mock: "accounts")
        phone.showSidebar()
        phone.tap("Settings")
        phone.tap("Profiles")
        phone.tap("Add profile")
        let account = { (device: String) in phone.text(saying: "Already signed in on \(device)") }
        let choose = { (device: String) in
            phone.tap("Switch device")
            phone.choice(device).tap()
            phone.shown(phone.app.staticTexts[device].firstMatch, "\(device), once you chose it")
        }
        phone.shown(phone.named("Switch device"), "the device it asks first")
        choose("studio")
        phone.see(account("studio"), "studio's account")
        Phone.never("macbook answered late, and its account replaced studio's") {
            account("macbook").exists || !account("studio").exists
        }
        phone.shoot("accounts-studio")
        choose("home")
        phone.leaves(account("studio"), "studio's account, once home can't say its own,")
        XCTAssertFalse(account("macbook").exists, "home shows macbook's account")
        phone.shoot("accounts-home")
        choose("macbook")
        phone.see(account("macbook"), "macbook's account, once you go back to it")
        XCTAssertFalse(account("studio").exists, "macbook shows studio's account")
    }
}
