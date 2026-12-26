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

            Core.Suggestions { id: pool; into: to }
            Core.Recipients { id: to }
            Core.ChipPeople { id: people }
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
        { name: "Platform team", nameMarks: "0+1", address: "Group · 11 people · Work", kind: "group" },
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
        verify(!part(part(popup, "suggestion1"), "suggestionTrailing").visible)
        compare(part(part(popup, "suggestion2"), "suggestionTrailing").text, "Example Ltd")
        const last = part(popup, "suggestion3")
        verify(part(last, "suggestionLine").visible)
        verify(part(last, "suggestionSign").visible)
        verify(part(popup, "suggestion0").marked)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        said(host.pool, "accept 1")
        compare(host.field.input.text, "")
        verify(part(host.field, "toChip0").isGroup)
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
        compare(host.to.count, 0)
        keyClick(Qt.Key_Up)
        verify(part(popup.contentItem, "suggestion2").marked)
    }

    function test_enter_after_an_address_does_not_ask_the_directory() {
        const host = write([{ name: "Search Example Ltd for “q@example.org”", kind: "ask-directory" }], "q@example.org")
        verify(!part(part(host.field, "completion").contentItem, "suggestion0").marked)
        keyClick(Qt.Key_Return)
        compare(host.to.count, 1)
        compare(host.to.get(0).address, "q@example.org")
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
        compare(host.to.count, 1)
        verify(host.to.get(0).invalid)
    }

    function withGroup(): var {
        const host = createTemporaryObject(writingComponent, testCase)
        host.people.fill(false)
        host.to.putGroup("Platform team", 11)
        host.to.put("Sam Lee <sam.lee@example.org>")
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
        compare(part(panel, "peopleTitle").text, "The 2 people in Platform team")
        verify(!part(panel, "personBox").visible)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        said(host.people, "close")
        tryCompare(chip, "activeFocus", true)
        keyClick(Qt.Key_Delete)
        said(host.to, "removeRow 0")
    }

    function test_somebody_of_a_group_is_left_out_with_the_keyboard() {
        const host = withGroup()
        host.people.fill(true)
        const chip = part(host.field, "toChip0")
        chip.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = part(host.menu, "groupChipMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-leave-out"))
        const panel = part(host.menu, "contactPeople")
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        said(host.people, "toggle 1")
        const row = part(panel, "person-1")
        compare(row.Accessible.checked, false)
        compare(host.people.actText, "Leave 1 person out")
        host.people.act()
        tryCompare(panel, "visible", false)
    }

    // What comes late doesn't put somebody else under the mark.
    function test_the_mark_stays_with_whom_it_is_on() {
        const host = write(found, "p")
        const popup = part(host.field, "completion")
        keyClick(Qt.Key_Down)
        compare(popup.marked, 1)
        host.pool.insert(0, host.pool.line({ name: "Pia Holm", address: "pia@example.com", initials: "PH" }))
        tryCompare(popup, "marked", 2)
        compare(popup.current.name, "Platform team")
        host.pool.remove(2)
        tryCompare(popup, "marked", 0)
        verify(!popup.chosen)
    }

    // The answer stands where the line was that asked.
    function test_the_mark_goes_to_whom_the_directory_found() {
        const host = write([found[0], found[3]], "p")
        const popup = part(host.field, "completion")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(popup, "waits", true)
        host.pool.remove(1)
        host.pool.show(found[2])
        tryCompare(popup, "takes", true)
        compare(popup.current.name, "Paul Novak")
        keyClick(Qt.Key_Return)
        compare(host.to.get(0).address, "paul.novak@example.com")
    }

    // Two companies: "p" is asked of the second one only, whose people push the lines down.
    function askSecond(): var {
        const host = write([{ name: "Search Acme for “p”", kind: "ask-directory", company: "Acme" }, found[3]], "p")
        const popup = part(host.field, "completion")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        compare(popup.current.company, "Example Ltd")
        keyClick(Qt.Key_Return)
        said(host.pool, "accept 1")
        verify(popup.waits)
        return host
    }
    function answers(host: var, people: var) {
        host.pool.remove(1)
        people.forEach((one, row) => host.pool.insert(row, host.pool.line(one)))
    }
    function asked(host: var): var {
        return host.pool.calls.filter(call => call.startsWith("accept"))
    }

    function test_an_answer_never_marks_another_directory_data() {
        const pia = { name: "Pia Holm", address: "pia@example.com", initials: "PH", kind: "directory-person", trailing: "Example Ltd" }
        return [
            { tag: "one person", people: [found[2]], more: false },
            { tag: "two people", people: [found[2], pia], more: false },
            { tag: "more than are shown", people: [found[2], pia], more: true }
        ]
    }
    function test_an_answer_never_marks_another_directory(data: var) {
        const host = askSecond()
        const popup = part(host.field, "completion")
        answers(host, data.people)
        if (data.more)
            host.pool.show({ name: "There are more. Type more of the name.", kind: "nobody" })
        tryCompare(popup, "marked", 0)
        verify(popup.takes)
        compare(popup.current.name, "Paul Novak")
        keyClick(Qt.Key_Return)
        compare(asked(host), ["accept 1", "accept 0"])
        compare(host.to.get(0).address, "paul.novak@example.com")
    }

    // Enter right behind the answer, before the mark had time to follow by itself.
    function test_a_quick_enter_takes_whom_the_chosen_directory_found() {
        const host = askSecond()
        answers(host, [found[2]])
        keyClick(Qt.Key_Return)
        compare(asked(host), ["accept 1", "accept 0"])
        compare(host.to.get(0).address, "paul.novak@example.com")
    }

    function test_a_directory_that_is_gone_leaves_the_other_unasked() {
        const host = askSecond()
        const popup = part(host.field, "completion")
        answers(host, [])
        tryCompare(popup, "chosen", false)
        compare(popup.lineCount, 1)
        verify(!popup.takes)
        keyClick(Qt.Key_Return)
        compare(asked(host), ["accept 1"])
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
