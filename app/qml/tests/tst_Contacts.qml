import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The contacts as the third place: the left pane, the list, the person or group, and the keys of §4.5 (DESIGN §3.37, §3.44).
TestCase {
    id: testCase

    name: "Contacts"
    width: 1300
    height: 800
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            id: host

            property alias contacts: contacts
            property alias places: places
            property alias details: details
            property alias form: form
            property alias groups: groups
            property alias people: people
            property alias twins: twins
            property alias commands: commands
            property alias nextMeeting: nextMeeting
            property bool narrow: false
            property var asked: []

            width: 1200
            height: 760

            Core.Contacts { id: contacts }
            Core.ContactsPane { id: places }
            Core.ContactDetails { id: details }
            Core.ContactForm { id: form }
            Core.ContactGroups { id: groups }
            Core.GroupPeople { id: people }
            Core.ContactTwins { id: twins }
            Core.NextMeeting { id: nextMeeting }
            Core.Commands { id: commands }

            Loader {
                id: loader

                active: false
                anchors.fill: parent
                sourceComponent: Item {
                    property alias pane: panePart
                    property alias screen: screenPart

                    ContactsPlaces {
                        id: panePart

                        visible: !host.narrow
                        width: Theme.folderPaneWidth
                        height: parent.height
                        places: host.places
                        commands: host.commands
                        nextMeeting: host.nextMeeting
                        onNewContactRequested: host.asked = host.asked.concat(["new"])
                        onSignInRequested: host.asked = host.asked.concat(["sign in"])
                        onPlaceChosen: (byKeyboard) => host.asked = host.asked.concat(["place " + byKeyboard])
                    }
                    ContactsScreen {
                        id: screenPart

                        x: host.narrow ? 0 : panePart.width
                        width: parent.width - x
                        height: parent.height
                        narrow: host.narrow
                        contacts: host.contacts
                        details: host.details
                        form: host.form
                        groups: host.groups
                        people: host.people
                        twins: host.twins
                        onNewContactRequested: host.asked = host.asked.concat(["new"])
                        onListWidthMoved: (size) => listWidth = size
                    }
                }
            }
            readonly property ContactsPlaces pane: loader.item?.pane ?? null
            readonly property ContactsScreen screen: loader.item?.screen ?? null

            function begin() { loader.active = true }
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop|Unable to assign/)
    }
    function cleanupTestCase() {
        Session.reset()
    }

    function make(what: string, size: var): var {
        const host = createTemporaryObject(hostComponent, testCase, size ?? {})
        host.contacts.fill()
        host.places.fill()
        host.groups.fill()
        host.people.fill()
        if (what === "group")
            host.details.showGroup()
        else if (what === "readOnly")
            host.details.showReadOnly()
        else if (what !== "nobody")
            host.details.showPerson()
        host.begin()
        waitForRendering(host)
        host.contacts.calls = []
        return host
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function list(host: var): var {
        const control = part(host, "contactsList")
        control.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(control, "activeFocus", true)
        return control
    }
    function said(object: var, call: string) {
        verify(object.calls.includes(call), call + " in " + object.calls.join("; "))
    }
    function textsUnder(item: Item): var {
        let found = []
        for (const child of item.children) {
            if (child.visible && typeof child.text === "string" && child.text.length > 0)
                found.push(child.text)
            found = found.concat(textsUnder(child))
        }
        return found
    }

    // --- The list ---

    function test_the_people_stand_under_their_letters() {
        const host = make()
        compare(part(host, "contactsTitle").text, "All contacts")
        compare(part(host, "contactsCount").text, "214")
        const letter = part(host, "contact0")
        compare(letter.Accessible.role, Accessible.Heading)
        compare(letter.height, Theme.groupHeaderHeight)
        const lena = part(host, "contact1")
        compare(lena.height, Theme.contactRow)
        compare(part(lena, "contactName").text, "Lena Fischer")
        verify(part(lena, "contactSelection").visible)
        verify(lena.Accessible.selected)
        compare(part(lena, "contactStar").glyph, "star-on")
        compare(part(part(host, "contact2"), "contactStar").visible, false)
    }

    function test_the_chosen_person_is_in_the_accent_only_in_the_window_in_front() {
        const host = make()
        const row = part(host, "contact1")
        row.windowActive = true
        compare(row.ink, Theme.accentOn)
        row.windowActive = false
        compare(row.ink, Theme.text)
        compare(row.secondary, Theme.textSoft)
    }

    function test_a_click_chooses_and_the_keyboard_stays_in_the_list() {
        const host = make()
        mouseClick(part(part(host, "contact2"), "contactBody"))
        said(host.contacts, "choose 2")
        compare(part(host, "contactsList").activeFocus, true)
        compare(part(host, "contactsList").visualFocus, false)
    }

    function test_the_keys_go_through_the_people() {
        const host = make()
        list(host)
        keyClick(Qt.Key_Down)
        compare(host.contacts.currentRow, 2)
        keyClick(Qt.Key_Down)
        compare(host.contacts.currentRow, 4)
        keyClick(Qt.Key_End)
        compare(host.contacts.currentRow, 13)
        keyClick(Qt.Key_Home)
        compare(host.contacts.currentRow, 1)
        keyClick("m")
        said(host.contacts, "goToLetter m")
        compare(host.contacts.get(host.contacts.currentRow).name, "Mara Lindqvist")
        keyClick(Qt.Key_PageDown)
        verify(host.contacts.calls.some(call => /^move [1-9]/.test(call)))
        keyClick(Qt.Key_Delete)
        said(host.contacts, "deleteChosen")
    }

    function test_enter_goes_to_the_person_and_escape_back() {
        const host = make()
        list(host)
        keyClick(Qt.Key_Return)
        const page = part(host, "contactPage")
        tryCompare(page, "activeFocus", true)
        keyClick(Qt.Key_Escape)
        tryCompare(part(host, "contactsList"), "activeFocus", true)
    }

    function test_several_are_ticked_with_the_keys_and_the_pointer() {
        const host = make()
        const control = list(host)
        keyClick(Qt.Key_Space, Qt.ControlModifier)
        compare(host.contacts.selecting, true)
        verify(part(part(host, "contact1"), "contactBox").visible)
        verify(!part(part(host, "contact1"), "contactFace").visible)
        keyClick(Qt.Key_A, Qt.ControlModifier)
        compare(host.contacts.everything, true)
        verify(part(host, "contactsSelection").visible)
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        said(host.contacts, "extend 1")
        keyClick(Qt.Key_Escape)
        compare(host.contacts.selecting, false)
        verify(control.activeFocus)
        mouseClick(part(part(host, "contact4"), "contactBody"), 100, 10, Qt.LeftButton, Qt.ControlModifier)
        said(host.contacts, "toggle 4")
        mouseClick(part(part(host, "contact7"), "contactBody"), 100, 10, Qt.LeftButton, Qt.ShiftModifier)
        said(host.contacts, "toggleTo 7")
        mouseClick(part(part(host, "contact2"), "contactBody"))
        said(host.contacts, "toggle 2")
    }

    function test_the_menu_opens_at_the_row_and_for_the_ticked_ones() {
        const host = make()
        const menu = part(host.screen, "contactsMenu")
        mouseClick(part(part(host, "contact4"), "contactBody"), 60, 20, Qt.RightButton)
        said(host.contacts, "choose 4")
        said(host.contacts, "openMenu 4")
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        list(host)
        host.contacts.toggle(1)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        said(host.contacts, "openMenu -1")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-write"))
        tryVerify(() => host.contacts.calls.includes("runMenu write"))
    }

    function test_the_list_is_sorted_from_its_button() {
        const host = make()
        mouseClick(part(host, "sortContacts"))
        const menu = part(part(host, "sortContacts"), "sortMenu")
        tryCompare(menu, "opened", true)
        verify(part(menu, "menu-last").marked)
        mouseClick(part(menu, "menu-first"))
        tryVerify(() => host.contacts.calls.includes("setSort first"))
    }

    function test_the_core_hears_what_is_in_sight() {
        const host = make()
        const rows = part(host, "contactsList").contentItem
        verify(rows.lastRow > 5)
        compare(rows.firstRow, 0)
        host.contacts.calls = []
        host.height = 300
        tryVerify(() => host.contacts.calls.some(call => call.startsWith("wants 0 ")))
    }

    function test_the_first_name_of_a_letter_comes_with_the_letter() {
        const host = make("", { height: 260 })
        const rows = part(host, "contactsList").contentItem
        host.contacts.revealRequested(13)
        verify(rows.contentY > 0)
        host.contacts.revealRequested(1)
        compare(rows.contentY, rows.originY)
    }

    function test_a_row_that_is_not_read_yet_is_a_bar() {
        const host = make()
        host.contacts.setProperty(2, "isHere", false)
        const row = part(host, "contact2")
        compare(row.height, Theme.contactRow)
        verify(part(row, "contactPlaceholder").item)
        verify(!part(row, "contactFace").visible)
    }

    function test_signs_data() {
        return [{ tag: "offline", glyph: "offline" }, { tag: "question", glyph: "info" }, { tag: "error", glyph: "error" }]
    }
    function test_signs(data) {
        const host = make()
        host.contacts.setProperty(2, "sign", data.tag)
        const sign = part(part(host, "contact2"), "contactSign")
        compare(sign.glyph, data.glyph)
        if (data.tag === "error")
            compare(sign.color, Theme.negative)
    }

    function test_the_notice_at_the_end() {
        const host = make()
        host.contacts.append(host.contacts.row({ piece: "notice", noticeIcon: "info", noticeText: "The stars of people in Work stay on this computer." }))
        waitForRendering(host)
        const row = part(host, "contact14")
        verify(row.height > Theme.space24)
        compare(row.Accessible.role, Accessible.StaticText)
        verify(!row.Accessible.selectable)
    }

    // --- Nobody there ---

    function test_first_load() {
        const host = make("nobody")
        host.contacts.page("loading", "", "Getting your contacts… · Work", "")
        verify(part(host, "contactsLoading").visible)
        verify(!part(host, "contactsPage").visible)
        compare(part(host, "selectContacts").enabled, false)
        compare(part(host, "contactsLoading").Accessible.name, "Getting your contacts… · Work")
    }

    function test_pages_data() {
        return [
            { tag: "empty", title: "No contacts yet", action: "New contact", glyph: "empty-people" },
            { tag: "no-account", title: "None of your accounts keeps contacts", action: "Add a contacts account", glyph: "empty-people" },
            { tag: "offline", title: "Nothing here yet", action: "", glyph: "empty-offline" },
            { tag: "directory", title: "", action: "", glyph: "empty-search" }
        ]
    }
    function test_pages(data) {
        const host = make("nobody")
        list(host)
        host.contacts.page(data.tag, data.title, "Words about it.", data.action)
        const page = part(host, "contactsPage")
        verify(page.visible)
        compare(page.glyph, data.glyph)
        // The keyboard stands on something.
        tryVerify(() => testCase.Window.window.activeFocusItem !== part(host, "contactsList"))
        if (data.action.length > 0) {
            tryCompare(page.button, "activeFocus", true)
            keyClick(Qt.Key_Return)
            tryVerify(() => host.contacts.calls.includes("pageActed"))
        }
    }

    function test_one_more_permission() {
        const host = make()
        host.contacts.banner = {
            id: "allow", icon: "info", title: "Your contacts are not here yet", text: "my-mail needs one more permission from Microsoft.",
            actions: [{ id: "allow", text: "Allow contacts", icon: "", kind: "primary" }, { id: "later", text: "Not now", icon: "", kind: "secondary" }]
        }
        const banner = part(host, "contactsBanner")
        verify(banner.visible)
        waitForRendering(banner)
        mouseClick(part(banner, "action-later"))
        said(host.contacts, "bannerActed later")
        tryCompare(banner, "visible", false)
    }

    // --- The left pane ---

    function test_the_places() {
        const host = make()
        verify(part(part(host, "place0"), "placeSelection").visible)
        compare(part(part(host, "place3"), "placeChevron").glyph, "chevron-down")
        compare(part(part(host, "place3"), "placeProvider").text, "Microsoft 365")
        compare(part(part(host, "place7"), "placeIcon").glyph, "search")
        mouseClick(part(part(host, "place6"), "placeBody"))
        said(host.places, "choose 6")
        compare(host.asked, ["place false"])
        mouseClick(part(part(host, "place3"), "placeBody"))
        said(host.places, "setExpanded 3 false")
        mouseClick(part(host, "newContact"))
        compare(host.asked, ["place false", "new"])
    }

    // What the star means is said on the row the keys are on, and on no other.
    function test_the_star_is_explained_by_keyboard() {
        const host = make()
        list(host)
        let at = 0
        while (host.contacts.get(at).name !== "Sam Lee")
            ++at
        for (let step = 0; host.contacts.currentRow !== at && step < at; ++step)
            keyClick(Qt.Key_Down)
        compare(host.contacts.currentRow, at)
        const tip = part(part(host, "contact" + at), "starToolTip")
        tryCompare(tip, "opened", true)
        verify(tip.text.includes("Kept on this computer"))
        keyClick(Qt.Key_Up)
        tryCompare(tip, "visible", false)
    }

    function test_the_places_with_the_keys() {
        const host = make()
        host.pane.focusPlaces(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        said(host.places, "choose 1")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Left)
        said(host.places, "setExpanded 3 false")
        keyClick(Qt.Key_Right)
        said(host.places, "setExpanded 3 true")
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Delete)
        said(host.places, "deleteRow 11")
        verify(!host.contacts.calls.includes("deleteChosen"))
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Space)
        said(host.places, "choose 0")
    }

    function test_a_group_is_renamed_in_place() {
        const host = make()
        host.pane.focusPlaces(Qt.TabFocusReason)
        for (let at = 0; at < 6; ++at)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_F2)
        said(host.places, "rename 6")
        const row = part(host, "place6")
        tryVerify(() => row.rename && row.rename.input.activeFocus)
        row.rename.input.selectAll()
        for (const letter of "Board")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.places.editProblem.length > 0)
        verify(row.naming)
        row.rename.input.selectAll()
        for (const letter of "Crew")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        tryCompare(row, "naming", false)
        compare(host.places.get(6).name, "Crew")
        tryCompare(part(host, "contactPlaces"), "activeFocus", true)
    }

    function test_the_menu_of_a_group() {
        const host = make()
        mouseClick(part(part(host, "place5"), "placeBody"), 60, 10, Qt.RightButton)
        const menu = part(host.pane, "placeMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-delete-group"))
        tryVerify(() => host.places.calls.includes("runMenu delete-group"))
    }

    function test_an_account_that_needs_a_sign_in() {
        const host = make()
        host.places.setProperty(3, "needsSignIn", true)
        const row = part(host, "place3")
        compare(part(row, "placeIcon").glyph, "warning")
        waitForRendering(row)
        mouseClick(part(row, "placeSignIn"))
        said(host.places, "signInAgain 3")
        compare(host.asked, ["sign in"])
    }

    function test_marks_of_a_place() {
        const host = make()
        host.places.setProperty(4, "readOnly", true)
        host.places.setProperty(5, "sign", "error")
        host.places.setProperty(6, "count", "")
        host.places.setProperty(6, "isLoading", true)
        verify(part(part(host, "place4"), "placeLock").visible)
        compare(part(part(host, "place5"), "placeSign").color, Theme.negative)
        verify(part(part(host, "place6"), "placeLoading").visible)
    }

    // --- The switch between the places ---

    function test_the_switch_has_the_word_of_the_place_one_is_in() {
        const host = make()
        const contacts = part(host.pane, "showContacts")
        const mail = part(host.pane, "showMail")
        verify(contacts.visible && contacts.current && !contacts.signOnly)
        verify(mail.signOnly && part(host.pane, "showCalendar").signOnly)
        compare(mail.width, Theme.control)
        compare(mail.Accessible.name, "Mail")
        mouseMove(mail)
        tryCompare(part(mail, "segmentToolTip"), "opened", true)
        compare(part(mail, "segmentToolTip").text, "Mail (Ctrl+1)")
        mouseClick(mail)
        said(host.commands, "show-mail")
    }

    Component {
        id: footComponent

        PaneFoot {
            property Core.NextMeeting meeting: Core.NextMeeting {}

            width: 240
            nextMeeting: meeting
            commands: Core.Commands {
                // One that has none.
                Component.onCompleted: {
                    for (let row = count - 1; row >= 0; --row) {
                        if (get(row).commandId === "show-contacts")
                            remove(row)
                    }
                }
            }
        }
    }
    function test_without_contacts_the_switch_stays_as_it_was() {
        const foot = createTemporaryObject(footComponent, testCase)
        verify(!part(foot, "showContacts").visible)
        verify(!part(foot, "showMail").signOnly)
        verify(!part(foot, "showCalendar").signOnly)
    }

    // --- The person ---

    function test_the_person() {
        const host = make()
        compare(part(host, "contactPageName").text, "Lena Fischer")
        compare(part(host, "contactPicture").width, Theme.contactAvatar)
        compare(part(host, "contactPageStar").Accessible.name, "In Favourites")
        const first = part(host, "contactFact0")
        verify(part(first, "factLink").visible)
        mouseClick(part(first, "factLink"))
        said(host.details, "actField 0")
        mouseClick(part(first, "factCopy"))
        said(host.details, "copyField 0")
        compare(part(first, "factCopy").text, "Copied")
        const birthday = part(host, "contactFact4")
        verify(!part(birthday, "factLink").visible)
        mouseClick(part(birthday, "factAction"))
        said(host.details, "actField 4")
        mouseClick(part(host, "lately1"))
        said(host.details, "openLately 1")
        mouseClick(part(host, "contactSeparate"))
        said(host.details, "separate")
        mouseClick(part(host, "contactPageStar"))
        compare(part(host, "contactPageStar").iconName, "star")
    }

    function test_the_keys_of_the_person() {
        const host = make()
        list(host)
        keyClick(Qt.Key_R, Qt.ControlModifier)
        said(host.details, "act write")
        keyClick(Qt.Key_N, Qt.ControlModifier)
        compare(host.asked, ["new"])
        part(host, "contactPage").focusPage(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        said(host.details, "act delete")
        verify(!host.contacts.calls.includes("deleteChosen"))
        keyClick(Qt.Key_F2)
        said(host.details, "act edit")
        tryCompare(part(host.screen, "contactForm"), "opened", true)
    }

    function test_a_mac_s_key_named_delete_deletes() {
        Session.system = "macos"
        const host = make()
        list(host)
        keyClick(Qt.Key_Backspace)
        said(host.contacts, "deleteChosen")
        part(host, "contactPage").focusPage(Qt.TabFocusReason)
        keyClick(Qt.Key_Backspace)
        said(host.details, "act delete")
        compare(part(host, "contactTool-delete").shortcut, "Backspace")
    }

    // More rows are marked and let go again: the row is another one then, and the page still shows the person from before.
    function test_delete_on_the_page_is_about_whom_it_shows() {
        const host = make()
        list(host)
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        said(host.contacts, "extend 1")
        keyClick(Qt.Key_Escape)
        compare(host.contacts.markedCount, 0)
        part(host, "contactPage").focusPage(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        said(host.details, "act delete")
        verify(!host.contacts.calls.includes("deleteChosen"))
    }

    function test_the_toolbar_is_one_stop() {
        const host = make()
        const bar = part(host, "contactToolbar")
        part(host, "contactPage").focusPage(Qt.TabFocusReason)
        tryVerify(() => part(bar, "contactTool-edit").activeFocus)
        keyClick(Qt.Key_End)
        verify(part(bar, "contactTool-more").activeFocus)
        keyClick(Qt.Key_Return)
        const menu = part(host, "contactMenu")
        tryCompare(menu, "opened", true)
        compare(part(menu, "menu-contact-lists").enabled, false)
        keyClick(Qt.Key_Return)
        tryCompare(part(host.screen, "contactTwins"), "opened", true)
    }

    function test_the_page_is_a_tab_order_that_follows_the_reading() {
        const host = make()
        part(host, "contactPage").focusPage(Qt.TabFocusReason)
        const order = []
        for (let at = 0; at < 6; ++at) {
            keyClick(Qt.Key_Tab)
            order.push(testCase.Window.window.activeFocusItem.objectName)
        }
        compare(order, ["contactPageStar", "action-write", "action-new-meeting", "action-mail-with", "factLink", "factCopy"])
    }

    function test_a_group() {
        const host = make("group")
        const page = part(host, "contactPage")
        verify(part(part(host, "contactPicture"), "groupSign").visible)
        verify(!part(host, "contactPageStar").visible)
        verify(!part(host, "contactFacts").visible)
        const warning = part(host, "contactNotice-no-address")
        mouseClick(part(warning, "action-add-address"))
        said(host.details, "noticeActed no-address add-address")
        page.focusPage(Qt.TabFocusReason)
        keyClick(Qt.Key_F2)
        said(host.details, "act rename")
        keyClick(Qt.Key_Delete)
        said(host.details, "act delete-group")
        verify(!host.contacts.calls.includes("deleteChosen"))
    }

    // The first one goes: the one after it takes its place, and was heard already.
    function test_a_notice_is_said_once() {
        const host = make()
        const page = part(host, "contactPage")
        const heard = []
        page.announced.connect(text => heard.push(text))
        host.details.showGroup()
        tryVerify(() => heard.length === 2)
        verify(heard[1].startsWith("Rosa Duarte"))
        host.details.notices = host.details.notices.slice(1)
        wait(20)
        compare(heard.length, 2)
        host.details.notices = [Object.assign({}, host.details.notices[0], { text: "Other words." })]
        tryVerify(() => heard.length === 3)
        compare(heard[2], "Other words.")
        // In another group the same words are news.
        host.details.name = "Rowing club"
        tryVerify(() => heard.length === 4)
    }

    function test_somebody_who_can_only_be_read() {
        const host = make("readOnly")
        verify(part(host, "contactLock").visible)
        mouseClick(part(host, "contactTool-copy-here"))
        said(host.details, "act copy-here")
    }

    function test_nobody_chosen_has_an_empty_page() {
        const host = make("nobody")
        verify(!part(host, "contactPageBody").visible)
        verify(!part(host, "contactToolbar").visible)
        list(host)
        keyClick(Qt.Key_F2)
        compare(host.details.calls, [])
    }

    function test_text_of_others_is_never_rich() {
        const host = make()
        host.details.name = "<b>Lena</b>"
        host.details.fields = [host.details.field("n", "Notes", "<img src='http://example.com/x.png'>")]
        compare(part(host, "contactPageName").textFormat, Text.PlainText)
        compare(part(part(host, "contactFact0"), "factValue").textFormat, Text.PlainText)
        compare(part(part(host, "contactFact0"), "factLink").contentItem.textFormat, Text.PlainText)
    }

    // --- The panes ---

    function test_the_line_between_the_panes() {
        const host = make()
        const line = part(host, "contactsSplitter")
        line.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        compare(part(host, "contactsPane").width, Theme.listPaneWidth + Theme.splitterStep)
        host.width = Theme.folderPaneWidth + Theme.listPaneMin + Theme.readingPaneMin
        compare(part(host, "contactsPane").width, Theme.listPaneMin)
    }

    function test_one_pane_at_a_time() {
        const host = make("", { width: 500, narrow: true })
        const pane = part(host, "contactsPane")
        const page = part(host, "contactPage")
        compare(pane.width, 500)
        verify(!page.visible)
        mouseClick(part(part(host, "contact2"), "contactBody"))
        tryCompare(page, "visible", true)
        verify(!pane.visible)
        compare(part(host, "backToContacts").text, "Back to All contacts")
        verify(!findChild(part(host, "contactToolbar"), "contactTool-groups") || part(host, "contactToolbar").buttonOf("groups").width === Theme.control)
        compare(part(host, "contactPicture").width, Theme.personCardAvatar)
        compare(part(host, "contactFacts").labelWidth, Theme.scaled(Theme.fieldLabelNarrow))
        keyClick(Qt.Key_Left, Qt.AltModifier)
        tryCompare(part(host, "contactsList"), "activeFocus", true)
        verify(!page.visible)
        keyClick(Qt.Key_Return)
        tryCompare(page, "visible", true)
        mouseClick(part(host, "backToContacts"))
        tryCompare(pane, "visible", true)
        keyClick(Qt.Key_Return)
        tryCompare(page, "visible", true)
        mouseClick(part(host, "contactTool-delete"))
        tryCompare(pane, "visible", true)
    }

    function test_the_pane_with_the_keyboard_stays_when_the_window_gets_narrow() {
        const host = make()
        const button = part(host, "contactTool-edit")
        button.forceActiveFocus(Qt.TabFocusReason)
        host.narrow = true
        host.width = 500
        tryCompare(part(host, "contactsPane"), "visible", false)
        verify(part(host, "contactPage").visible)
        verify(button.activeFocus)
        host.narrow = false
        host.width = 1200
        verify(part(host, "contactsPane").visible)
        list(host)
        host.narrow = true
        host.width = 500
        verify(part(host, "contactsPane").visible)
        verify(!part(host, "contactPage").visible)
        verify(part(host, "contactsList").activeFocus)
    }

    function test_the_keyboard_leaves_the_toolbar_of_a_deleted_person_data() {
        return [
            { tag: "others are left", left: true, action: "", to: "contactsList" },
            { tag: "nobody is left", left: false, action: "New contact", to: "emptyPictureAction" },
            { tag: "nobody is left and nothing to do", left: false, action: "", to: "contactsWords" },
            { tag: "said by nobody", left: false, action: "", to: "contactsWords", silent: true },
        ]
    }
    function test_the_keyboard_leaves_the_toolbar_of_a_deleted_person(data) {
        const host = make()
        part(host, "contactTool-delete").forceActiveFocus(Qt.TabFocusReason)
        if (!data.left)
            host.contacts.page("empty", "No contacts yet", "Nobody is here.", data.action)
        host.details.empty()
        if (data.left)
            host.details.showPerson()
        else
            host.details.what = "none"
        if (!data.silent)
            host.details.finished()
        tryVerify(() => part(host, data.to).activeFocus)
        verify(part(host, data.to).visible)
        verify(part(host, data.to).visualFocus)
        compare(part(host, "contactToolbar").visible, data.left)
    }

    function test_the_keyboard_stays_in_the_toolbar_when_its_buttons_change() {
        const host = make()
        part(host, "contactTool-delete").forceActiveFocus(Qt.TabFocusReason)
        host.details.showGroup()
        const bar = part(host, "contactToolbar")
        tryVerify(() => bar.stop && bar.stop.activeFocus)
        verify(bar.stop.visualFocus)
    }

    function test_nothing_is_cut_with_large_text_data() {
        return [{ tag: "wide", size: {} }, { tag: "narrow", size: { width: 500, narrow: true } }]
    }
    function test_nothing_is_cut_with_large_text(data) {
        Session.textScale = 1.5
        const host = make("", data.size)
        host.screen.openPerson(false)
        waitForRendering(host)
        const page = part(host, "contactPage")
        for (const name of ["contactPageName", "contactActions", "contactFacts", "contactLately"]) {
            const item = part(page, name)
            const right = item.mapToItem(page, item.width, 0).x
            verify(right <= page.width, name)
        }
        for (const button of part(page, "contactActions").children)
            verify(button.x + button.width <= part(page, "contactActions").width + 1)
        Session.textScale = 1.0
    }
    function cleanup() {
        Session.textScale = 1.0
        Session.system = "linux"
    }
}
