import QtQuick
import QtTest
import MyMail
import "mock" as Core

// A person anywhere (DESIGN §3.38): the small card, the names that open it, groups and the directory while writing, and the switch of an
// account's contacts (§3.35).
TestCase {
    id: testCase

    name: "PersonCard"
    width: 900
    height: 700
    visible: true
    when: windowShown

    Component {
        id: readingComponent

        Item {
            id: host

            property alias reading: reading
            property alias pane: pane
            property alias card: card
            property alias core: core
            property bool opens: true
            property var last: null

            width: 700
            height: 640

            Core.Reading { id: reading }
            Core.Commands { id: commands }
            Core.PersonCard { id: core }
            ReadingPane {
                id: pane

                anchors.fill: parent
                reading: reading
                commands: commands
                htmlView: Item {}
                opensPeople: host.opens
                onPersonRequested: (row, address, name, place, asker, byKeyboard) => {
                    host.last = { row: row, address: address, name: name, asker: asker, byKeyboard: byKeyboard }
                    card.showFor(address, name, "a1", place, asker, byKeyboard)
                }
            }
            ContactCard {
                id: card

                card: core
            }
        }
    }
    Component {
        id: peopleComponent

        EventPeople {
            property var asked: []

            width: 500
            details: ({
                peopleText: "You invited 2 people", remindText: "",
                people: [
                    { name: "Priya Raman", address: "priya.raman@example.com", initials: "PR", answer: "accepted", answerText: "Accepted",
                      spokenName: "Priya Raman, accepted" },
                    { name: "Room 4", initials: "R", answer: "none", answerText: "No answer", spokenName: "Room 4, no answer" }
                ]
            })
            opensPeople: true
            onPersonRequested: (address, name, place, asker, byKeyboard) => asked = asked.concat([address + " " + name + " " + byKeyboard])
        }
    }

    // What the writing window's objects have with contacts.
    component Pool: ListModel {
        property var calls: []
        property var answer: []

        function search(field: string, text: string) {
            calls = calls.concat(["search " + text])
            clear()
            for (const one of answer)
                append(Object.assign({ name: "", nameMarks: "", address: "", addressMarks: "", initials: "", kind: "person", trailing: "" }, one))
        }
        function accept(row: int) {
            calls = calls.concat(["accept " + row])
            if (get(row).kind === "ask-directory") {
                remove(row)
                append({ name: "Searching Example Ltd…", nameMarks: "", address: "", addressMarks: "", initials: "", kind: "searching", trailing: "" })
            } else {
                clear()
            }
        }
    }
    component Chosen: ListModel {
        property var calls: []
        property var menu: []

        signal peopleRequested()

        function typed(text: string): string { return text }
        function commit(text: string) { calls = calls.concat(["commit " + text]) }
        function removeRow(row: int) {
            calls = calls.concat(["removeRow " + row])
            remove(row)
        }
        function takeBack(row: int): string {
            calls = calls.concat(["takeBack " + row])
            return ""
        }
        function openMenu(row: int) {
            calls = calls.concat(["openMenu " + row])
            const line = (command, text, group, keys) => ({ command: command, text: text, keys: keys, icon: "", destructive: false, group: group, available: true })
            menu = [line("show-people", "Show the 11 people", "1", ""), line("leave-out", "Leave somebody out…", "1", ""),
                    line("open-group", "Open the group", "1", ""), line("remove", "Remove", "2", "Delete")]
        }
        function runMenu(command: string) {
            calls = calls.concat(["runMenu " + command])
            if (command === "show-people" || command === "leave-out")
                peopleRequested()
        }
    }
    Component {
        id: writingComponent

        Item {
            property alias pool: pool
            property alias to: to
            property alias people: people
            property alias field: field
            property alias menu: groupMenu

            width: 620
            height: 420

            Pool { id: pool }
            Chosen { id: to }
            Core.GroupPeople { id: people }
            RecipientField {
                id: field

                width: parent.width
                label: "To"
                fieldName: "to"
                recipients: to
                suggestions: pool
                onMenuRequested: (row, chip, byKeyboard) => groupMenu.showFor(to, row, chip, byKeyboard)
            }
            RecipientGroupMenu {
                id: groupMenu

                people: people
            }
        }
    }
    Component {
        id: accountComponent

        SettingsAccount {
            id: page

            property var calls: []

            width: 640
            height: 500
            account: ({
                title: "Work", line: "alex@example.com", rows: [{ action: "name", title: "Name", line: "Work", button: "" }], problem: "", details: "", works: [],
                notice: { title: "", text: "", button: "" },
                question: { title: "", text: "", act: "" }, labels: [], labelsEmpty: "",
                contactsOffered: true, contactsShown: true, setContactsShown: (on) => page.calls = page.calls.concat([on])
            })
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop|Unable to assign/)
    }
    function cleanup() {
        Session.reset()
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function said(object: var, call: string) {
        verify(object.calls.includes(call), call + " in " + object.calls.join("; "))
    }

    // --- From a message ---

    function openMessage(properties: var): var {
        const host = createTemporaryObject(readingComponent, testCase, properties ?? {})
        host.reading.fill("message")
        waitForRendering(host)
        return host
    }

    function test_a_click_on_the_sender_opens_the_card() {
        const host = openMessage()
        const row = part(host, "senderRow")
        mouseClick(row, 60, 10)
        tryCompare(host.card, "opened", true)
        compare(host.last.address, row.address)
        compare(host.last.byKeyboard, false)
        said(host.core, "openFor " + row.address + " a1")
        compare(host.card.width, Theme.personCardWidth)
        // 8 px under the sender's words.
        const place = row.place.mapToItem(host.card.parent, 0, 0)
        compare(host.card.y, Math.round(place.y + row.place.height + Theme.space8))
        verify(!findChild(host, "senderDetails"))
    }

    function test_enter_opens_it_and_escape_goes_back_to_the_name() {
        const host = openMessage()
        const row = part(host, "senderRow")
        row.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(host.card, "opened", true)
        compare(host.last.byKeyboard, true)
        tryVerify(() => part(host.card, "action-write").activeFocus)
        keyClick(Qt.Key_Escape)
        tryCompare(host.card, "visible", false)
        tryCompare(row, "activeFocus", true)
        compare(host.core.calls.filter(call => call === "close").length, 1)
    }

    function test_the_details_have_an_arrow_of_their_own() {
        const host = openMessage()
        const row = part(host, "senderRow")
        const arrow = part(row, "senderDetailsArrow")
        verify(arrow.visible)
        compare(arrow.text, "Show details")
        mouseClick(arrow)
        tryVerify(() => findChild(host, "senderDetails"))
        compare(arrow.text, "Hide details")
        verify(!host.card.visible)
        // Everybody in the details has a card too.
        const person = part(part(host, "senderDetails"), "detailsPerson")
        verify(person.visible)
        waitForRendering(host)
        mouseClick(person)
        tryCompare(host.card, "opened", true)
        verify(!host.last.name.includes("<"))
    }

    function test_without_contacts_the_row_opens_the_details_as_before() {
        const host = openMessage({ opens: false })
        const row = part(host, "senderRow")
        verify(!part(row, "senderDetailsArrow").visible)
        mouseClick(row, 60, 10)
        tryVerify(() => findChild(host, "senderDetails"))
        verify(!part(part(host, "senderDetails"), "detailsPerson").visible)
        verify(!host.card.visible)
        compare(row.Accessible.expanded, true)
    }

    // --- The card ---

    function openCard(address: string, name: string): var {
        const host = openMessage()
        const row = part(host, "senderRow")
        host.card.showFor(address, name, "a1", row.place, row, true)
        tryCompare(host.card, "opened", true)
        waitForRendering(host.card.contentItem)
        return host
    }

    function test_somebody_known() {
        const host = openCard("priya.raman@example.com", "Priya Raman")
        compare(part(host.card, "cardName").text, "Priya Raman")
        verify(part(host.card, "cardStar").visible)
        mouseClick(part(host.card, "cardStar"))
        said(host.core, "act favourite")
        compare(part(host.card, "cardStar").iconName, "star-on")
        verify(host.card.opened)
        mouseClick(part(host.card, "tool-more"))
        const menu = part(host.card, "cardMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-copy-address"))
        tryVerify(() => host.core.calls.includes("runMenu copy-address"))
        mouseClick(part(host.card, "tool-open-contact"))
        said(host.core, "act open-contact")
        tryCompare(host.card, "visible", false)
    }

    function test_somebody_new() {
        const host = openCard("mateo.ortiz@example.net", "Mateo Ortiz")
        verify(!part(host.card, "cardStar").visible)
        compare(part(host.card, "cardLine").text, "Not in your contacts. First mail from them: 3 December.")
        mouseClick(part(host.card, "action-add"))
        said(host.core, "act add")
        tryCompare(host.card, "visible", false)
    }

    function test_the_card_stays_inside_the_window() {
        const host = openCard("priya.raman@example.com", "Priya Raman")
        const bottom = createTemporaryObject(placeComponent, testCase, { x: 860, y: 660 })
        host.card.close()
        tryCompare(host.card, "visible", false)
        host.card.showFor("priya.raman@example.com", "Priya Raman", "a1", bottom, bottom, false)
        tryCompare(host.card, "opened", true)
        verify(host.card.x + host.card.width <= 900 - host.card.margins)
        verify(host.card.y + host.card.height <= 660)
    }
    Component {
        id: placeComponent
        Item { width: 30; height: 20 }
    }

    function test_a_name_that_has_gone_opens_nothing() {
        const host = openMessage()
        const gone = createTemporaryObject(placeComponent, testCase)
        gone.visible = false
        host.card.showFor("priya.raman@example.com", "Priya Raman", "a1", gone, gone, false)
        verify(!host.card.visible)
        said(host.core, "close")
    }

    function test_names_are_never_rich() {
        const host = openCard("priya.raman@example.com", "<b>Priya</b>")
        compare(part(host.card, "cardName").textFormat, Text.PlainText)
        compare(part(host.card, "cardLine").textFormat, Text.PlainText)
    }

    // --- From an invitation ---

    function test_somebody_invited() {
        const list = createTemporaryObject(peopleComponent, testCase)
        waitForRendering(list)
        const first = part(part(list, "person0"), "personPress")
        mouseClick(first)
        first.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(list, "asked", ["priya.raman@example.com Priya Raman false", "priya.raman@example.com Priya Raman true"])
        // Without an address there is nobody to look for.
        verify(!part(part(list, "person1"), "personPress").visible)
    }

    // --- While writing ---

    readonly property var found: [
        { name: "Priya Raman", nameMarks: "0+1", address: "priya.raman@example.com", initials: "PR" },
        { name: "Platform team", nameMarks: "0+1", address: "Group · 11 people · Work", kind: "group", trailing: "11" },
        { name: "Paul Novak", nameMarks: "0+1", address: "paul.novak@example.com", initials: "PN", kind: "directory-person", trailing: "Example Ltd" },
        { name: "Search Example Ltd for “p”", kind: "ask-directory" }
    ]
    function write(answer: var, text: string): var {
        const host = createTemporaryObject(writingComponent, testCase)
        host.pool.answer = answer
        host.field.input.forceActiveFocus(Qt.TabFocusReason)
        for (const letter of text)
            keyClick(letter)
        tryCompare(part(host.field, "completion"), "opened", true)
        return host
    }

    function test_groups_and_the_directory_among_the_suggestions() {
        const host = write(found, "p")
        const popup = part(host.field, "completion").contentItem
        verify(part(part(popup, "suggestion1"), "suggestionGroup").visible)
        compare(part(part(popup, "suggestion1"), "suggestionTrailing").text, "11")
        compare(part(part(popup, "suggestion2"), "suggestionTrailing").text, "Example Ltd")
        const last = part(popup, "suggestion3")
        verify(part(last, "suggestionLine").visible)
        verify(part(last, "suggestionSign").visible)
        verify(part(popup, "suggestion0").marked)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        said(host.pool, "accept 1")
        compare(host.field.input.text, "")
    }

    function test_the_directory_is_asked_only_when_it_is_chosen() {
        const host = write(found, "p")
        for (let at = 0; at < 3; ++at)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        said(host.pool, "accept 3")
        // What was typed and the list stay, and "Searching…" can't be taken.
        compare(host.field.input.text, "p")
        const popup = part(host.field, "completion")
        verify(popup.visible)
        verify(!part(popup.contentItem, "suggestion3").marked)
        keyClick(Qt.Key_Return)
        compare(host.pool.calls.filter(call => call.startsWith("accept")), ["accept 3"])
        compare(host.to.calls, [])
        keyClick(Qt.Key_Up)
        verify(part(popup.contentItem, "suggestion2").marked)
    }

    function test_enter_after_an_address_does_not_ask_the_directory() {
        const host = write([{ name: "Search Example Ltd for “q@example.org”", kind: "ask-directory" }], "q@example.org")
        verify(!part(part(host.field, "completion").contentItem, "suggestion0").marked)
        keyClick(Qt.Key_Return)
        compare(host.to.calls, ["commit q@example.org"])
        verify(!host.pool.calls.some(call => call.startsWith("accept")))
    }

    function test_the_line_alone_is_reached_with_down() {
        const host = write([{ name: "Search Example Ltd for “q”", kind: "ask-directory" }], "q")
        keyClick(Qt.Key_Down)
        verify(part(part(host.field, "completion").contentItem, "suggestion0").marked)
        keyClick(Qt.Key_Return)
        said(host.pool, "accept 0")
    }

    function test_nobody_in_the_directory_lets_the_words_go_on() {
        const host = write([{ name: "Nobody at Example Ltd matches", kind: "nobody" }], "q")
        keyClick(Qt.Key_Down)
        verify(!part(part(host.field, "completion").contentItem, "suggestion0").marked)
        keyClick(Qt.Key_Return)
        compare(host.to.calls, ["commit q"])
    }

    function withGroup(): var {
        const host = createTemporaryObject(writingComponent, testCase)
        host.people.fill()
        host.to.append({ name: "Platform team · 11", address: "", invalid: false, readable: "", spokenName: "Platform team, group of 11, chip 1 of 2", isGroup: true })
        host.to.append({ name: "Sam Lee", address: "sam.lee@example.org", invalid: false, readable: "", spokenName: "Sam Lee", isGroup: false })
        waitForRendering(host)
        return host
    }

    function test_a_group_is_one_chip_with_a_menu() {
        const host = withGroup()
        const chip = part(host.field, "toChip0")
        compare(part(chip, "chipSign").glyph, "people")
        verify(!part(part(host.field, "toChip1"), "chipSign").visible)
        mouseClick(chip, 40, 12)
        const menu = part(host.menu, "groupChipMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-open-group"))
        tryVerify(() => host.to.calls.includes("runMenu open-group"))
        verify(!host.to.calls.some(call => call.startsWith("takeBack")))
    }

    function test_the_people_of_a_group_open_at_its_chip() {
        const host = withGroup()
        const chip = part(host.field, "toChip0")
        chip.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const menu = part(host.menu, "groupChipMenu")
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.to.calls.includes("runMenu show-people"))
        const panel = part(host.menu, "contactPeople")
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        tryCompare(chip, "activeFocus", true)
        keyClick(Qt.Key_Delete)
        said(host.to, "removeRow 0")
    }

    // --- An account's contacts ---

    function test_the_switch_of_an_account() {
        const page = createTemporaryObject(accountComponent, testCase)
        waitForRendering(page)
        const row = part(page, "accountContacts")
        verify(row.visible)
        verify(row.last && !part(page, "accountSetting0").last)
        mouseClick(part(row, "showContacts"))
        compare(page.calls, [false])
    }
    function test_an_account_without_contacts_has_no_switch() {
        const page = createTemporaryObject(accountComponent, testCase)
        page.account = Object.assign({}, page.account, { contactsOffered: undefined })
        verify(!part(page, "accountContacts").visible)
        verify(part(page, "accountSetting0").last)
    }
}
