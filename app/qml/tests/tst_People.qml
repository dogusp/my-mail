import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Encryption → People's keys (DESIGN §3.41): the list, one person, comparing a key and trusting a company, driven
// through the stand-in core objects (ARCHITECTURE §9.18).
TestCase {
    id: testCase

    name: "People"
    width: 960
    height: 720
    visible: true
    when: windowShown

    property var asked: []

    Component {
        id: harness

        Rectangle {
            property alias people: people
            property alias keys: keys
            property alias dialog: settingsDialog
            property alias steps: steps

            width: testCase.width
            height: testCase.height
            color: Theme.pane

            Core.Settings {
                id: settings
                sections: ["Accounts", "Encryption", "About"]
                section: 1
            }
            Core.Accounts { id: accounts }
            Core.SignIn { id: signIn }
            Core.KeyPage { id: keys }
            Core.PeopleKeys { id: people }

            SettingsDialog {
                id: settingsDialog

                settings: settings
                accounts: accounts
                signIn: signIn
                keys: keys
                people: people
                onFindKeyRequested: (address, name, fromKeyboard) => testCase.asked = [address, name, fromKeyboard]
            }
            PeopleKeyDialog {
                id: steps

                people: people
            }
        }
    }

    function init() {
        asked = []
    }
    function cleanup() {
        const window = testCase.Window.window
        window.width = testCase.width
        window.height = testCase.height
        Session.reset()
    }

    function part(owner: Item, name: string): Item {
        return findChild(owner, name)
    }

    // The page, opened with the button on Encryption.
    function openPage(): var {
        const h = createTemporaryObject(harness, testCase)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        const show = part(h.dialog.page, "peopleKeys")
        compare(show.text, "Show")
        show.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "people")
        waitForPolish(h)
        return h
    }

    function openPerson(): var {
        const h = openPage()
        h.dialog.page.focusRow(1, Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "person")
        waitForPolish(h)
        return h
    }

    function test_the_page_opens_and_goes_back_to_its_button() {
        const h = openPage()
        verify(h.people.calls.includes("open"))
        compare(h.dialog.page.title, "People's keys")
        verify(h.dialog.page.backButton.activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "")
        verify(h.people.calls.includes("leave"))
        tryVerify(() => part(h.dialog.page, "peopleKeys").activeFocus)
    }

    function test_the_rows_say_what_is_known() {
        const h = openPage()
        const list = part(h.dialog.page, "people")
        compare(list.count, 7)
        const second = list.itemAtIndex(1)
        compare(second.Accessible.name, "Mateo Ortiz, mateo.ortiz@example.net, New key, not compared")
        compare(second.Accessible.role, Accessible.ListItem)
        compare(second.ink, Theme.warning)
        verify(!part(second, "removeCompany1").visible)
        verify(part(list.itemAtIndex(6), "removeCompany6").visible)
    }

    function test_the_list_works_with_the_keyboard_alone() {
        const h = openPage()
        const list = part(h.dialog.page, "people")
        const control = part(h.dialog.page, "peopleList")
        const field = part(h.dialog.page, "peopleField")
        field.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(part(h.dialog.page, "peopleAdd").activeFocus)
        keyClick(Qt.Key_Tab)
        verify(control.activeFocus)
        verify(control.visualFocus)
        keyClick(Qt.Key_End)
        compare(list.currentIndex, 6)
        keyClick(Qt.Key_Down)
        compare(list.currentIndex, 6)
        // A company opens nothing, and Delete takes the trust back.
        keyClick(Qt.Key_Return)
        compare(h.dialog.subPage, "people")
        keyClick(Qt.Key_Delete)
        compare(h.people.calls[h.people.calls.length - 1], "removeRow 6")
        compare(list.count, 6)
        keyClick(Qt.Key_Home)
        compare(list.currentIndex, 0)
        keyClick(Qt.Key_PageDown)
        verify(list.currentIndex > 1)
        keyClick(Qt.Key_PageUp)
        compare(list.currentIndex, 0)
    }

    function test_the_field_searches_and_leads_into_the_list() {
        const h = openPage()
        const field = part(h.dialog.page, "peopleField")
        mouseClick(field)
        keyClick(Qt.Key_M)
        compare(h.people.calls[h.people.calls.length - 1], "search m")
        keyClick(Qt.Key_Down)
        verify(part(h.dialog.page, "peopleList").activeFocus)
    }

    function test_an_unknown_address_can_be_looked_for() {
        const h = openPage()
        h.people.clear()
        h.people.state = "not-found"
        h.people.emptyText = "Nobody matches “paul@example.com”."
        const find = part(h.dialog.page, "peopleFind")
        verify(!find.visible)
        h.people.wanted = "paul@example.com"
        tryVerify(() => find.visible)
        find.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => testCase.asked.length === 3)
        compare(testCase.asked, ["paul@example.com", "", true])
    }

    function test_a_file_and_why_it_was_refused() {
        const h = openPage()
        const add = part(h.dialog.page, "peopleAdd")
        mouseClick(add)
        compare(h.people.calls[h.people.calls.length - 1], "chooseFile")
        add.forceActiveFocus(Qt.TabFocusReason)
        h.people.adding = true
        verify(part(h.dialog.page, "peopleAdding").visible)
        compare(part(part(h.dialog.page, "peopleAdding"), "waitingWords").text, "Reading the file…")
        verify(add.activeFocus, "the keyboard stays where it is")
        h.people.adding = false
        verify(!part(h.dialog.page, "peopleAdding").visible)
        const problem = part(h.dialog.page, "peopleFileProblem")
        verify(!problem.visible)
        h.people.fileProblem = "This file has no key in it."
        verify(problem.visible)
    }

    function test_nobody_and_a_failure() {
        const h = openPage()
        h.people.clear()
        h.people.state = "none"
        verify(part(h.dialog.page, "noPeople").visible)
        h.people.state = "failed"
        h.people.failure = "Encryption doesn't work on this computer"
        verify(!part(h.dialog.page, "noPeople").visible)
        verify(part(h.dialog.page, "peopleFailure").visible)
        h.people.calls = []
        part(h.dialog.page, "peopleRetry").click()
        compare(h.people.calls, ["open"])
    }

    function test_a_person_and_back_to_the_row() {
        const h = openPerson()
        compare(h.dialog.page.title, "Mateo Ortiz")
        compare(part(h.dialog.page, "personNote").text, "2 keys")
        const always = part(h.dialog.page, "personAlways")
        always.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(h.people.calls[h.people.calls.length - 1], "setAlways true")
        part(h.dialog.page, "personSave").click()
        compare(h.people.calls[h.people.calls.length - 1], "save")
        part(h.dialog.page, "personFind").click()
        compare(testCase.asked.slice(0, 2), ["mateo.ortiz@example.net", "Mateo Ortiz"])
        h.dialog.page.backButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "people")
        // The page stayed open for the core.
        verify(!h.people.calls.includes("leave"))
        tryVerify(() => part(h.dialog.page, "peopleList").activeFocus)
        compare(part(h.dialog.page, "people").currentIndex, 1)
    }

    // "Show both keys" at a message.
    function test_a_person_is_opened_from_outside() {
        const h = createTemporaryObject(harness, testCase)
        h.dialog.openFromKeyboard()
        h.dialog.showPerson("mateo.ortiz@example.net")
        tryCompare(h.dialog, "subPage", "person")
        compare(h.dialog.page.title, "Mateo Ortiz")
        verify(h.people.calls.includes("showPerson mateo.ortiz@example.net"))
        h.dialog.page.backButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "people")
        // It is open already now, and in another place.
        h.dialog.showPerson("nadia.torres@example.org")
        tryCompare(h.dialog, "subPage", "person")
        compare(h.dialog.page.title, "Nadia Torres")
        // Who isn't here any more leaves the list.
        h.dialog.showPerson("nobody@example.org")
        waitForPolish(h)
        compare(h.dialog.subPage, "people")
    }

    function test_a_click_opens_a_person() {
        const h = openPage()
        mouseClick(part(h.dialog.page, "people").itemAtIndex(2), 80, 20)
        tryCompare(h.dialog, "subPage", "person")
        compare(h.dialog.page.title, "Nadia Torres")
    }

    function test_removing_goes_back_to_the_list() {
        const h = openPerson()
        const remove = part(h.dialog.page, "personRemove")
        remove.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "people")
        compare(part(h.dialog.page, "people").count, 6)
        tryVerify(() => part(h.dialog.page, "peopleList").activeFocus)
    }

    function test_removing_the_last_one_leaves_the_keyboard_somewhere() {
        const h = openPerson()
        h.people.clear()
        h.people.state = "none"
        h.people.canSearch = false
        h.people.person = ""
        tryCompare(h.dialog, "subPage", "people")
        tryVerify(() => part(h.dialog.page, "peopleAdd").activeFocus)
    }

    function test_comparing_a_key() {
        const h = openPerson()
        const button = findChild(h.dialog.page, "personKeyAct")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.steps.opened)
        const match = part(h.steps.contentItem, "keyMatch")
        tryVerify(() => match.visualFocus)
        // The Enter that opened it, pressed twice, says nothing about the key.
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(match.hold.gap + 20)
        verify(!h.people.calls.some(call => call.startsWith("say")))
        compare(part(h.steps.contentItem, "keyTitle").text, "Is this Mateo's key?")
        verify(part(h.steps.contentItem, "keyNotice").visible)
        verify(!part(h.steps.contentItem, "keyGroupsNote").visible)
        // Tab goes round inside the step.
        keyClick(Qt.Key_Tab)
        verify(part(h.steps.contentItem, "keyDiffer").activeFocus)
        keyClick(Qt.Key_Tab)
        verify(part(h.steps.contentItem, "keyLater").activeFocus)
        keyClick(Qt.Key_Tab)
        tryVerify(() => match.activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.steps.visible)
        verify(h.people.calls.includes("say true"))
        verify(!h.people.calls.includes("closeStep"))
        tryVerify(() => button.activeFocus)
    }

    function test_later_and_esc_decide_nothing_data() {
        return [{ tag: "later", esc: false }, { tag: "esc", esc: true }]
    }

    function test_later_and_esc_decide_nothing(data: var) {
        const h = openPerson()
        h.people.showStep("compare")
        tryVerify(() => h.steps.opened)
        if (data.esc)
            keyClick(Qt.Key_Escape)
        else
            part(h.steps.contentItem, "keyLater").click()
        tryVerify(() => !h.steps.visible)
        verify(h.people.calls.includes("closeStep"))
        verify(!h.people.calls.some(call => call.startsWith("say")))
        verify(h.dialog.visible)
    }

    // A question that waited for the open dialog comes when that is closed, and its safe answer has the keyboard.
    function test_a_question_that_waited_comes_after_the_dialog(data: var) {
        const h = openPerson()
        h.people.showStep("compare")
        tryVerify(() => h.steps.opened)
        const next = () => {
            if (h.people.step === "")
                h.people.showStep("trust")
        }
        h.people.stepChanged.connect(next)
        if (data.esc)
            keyClick(Qt.Key_Escape)
        else
            part(h.steps.contentItem, "keyLater").click()
        tryVerify(() => h.people.step === "trust" && h.steps.opened)
        h.people.stepChanged.disconnect(next)
        const refuse = part(h.steps.contentItem, "keyDistrust")
        tryVerify(() => refuse.activeFocus)
        // Nor is it an answer when a quick second press comes with it.
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(refuse.hold.gap + 20)
        compare(h.people.calls.filter(call => call === "closeStep").length, 1)
        verify(!h.people.calls.includes("trust"))
    }

    function test_a_question_that_waited_comes_after_the_dialog_data() {
        return test_later_and_esc_decide_nothing_data()
    }

    // Asked for at the very end of the fade, before the dialog follows: the end of the fade was the last step's.
    function test_a_step_that_comes_as_the_last_has_faded_away() {
        const h = openPerson()
        h.people.showStep("compare")
        tryVerify(() => h.steps.opened)
        const next = () => {
            if (!h.steps.visible)
                h.people.showStep("show")
        }
        h.steps.visibleChanged.connect(next)
        h.people.say(true)
        tryVerify(() => h.people.step === "show")
        h.steps.visibleChanged.disconnect(next)
        tryVerify(() => h.steps.opened)
        verify(!h.people.calls.includes("closeStep"))
    }

    // The same once more while it fades away.
    function test_the_same_step_again_while_it_fades_away() {
        const h = openPerson()
        h.people.showStep("show")
        tryVerify(() => h.steps.opened)
        keyClick(Qt.Key_Escape)
        verify(h.steps.keeper.leaving)
        h.people.showStep("show")
        wait(2 * Theme.fadeNormal + 50)
        verify(h.steps.opened)
        verify(!h.people.calls.includes("closeStep"))
    }

    function test_trusting_a_company_starts_on_the_safe_answer() {
        const h = openPage()
        part(h.dialog.page, "peopleAdd").forceActiveFocus(Qt.TabFocusReason)
        h.people.showStep("trust")
        tryVerify(() => h.steps.opened)
        const refuse = part(h.steps.contentItem, "keyDistrust")
        tryVerify(() => refuse.visualFocus)
        compare(refuse.variant, Button.Primary)
        const trust = part(h.steps.contentItem, "keyTrust")
        h.people.busy = true
        verify(!trust.enabled)
        h.people.busy = false
        // The next company of the file: the safe answer again.
        trust.forceActiveFocus(Qt.TabFocusReason)
        h.people.title = "Trust Example Group's certificate?"
        h.people.turn += 1
        tryVerify(() => refuse.activeFocus)
        trust.click()
        verify(h.people.calls.includes("trust"))
        tryVerify(() => !h.steps.visible)
    }

    function test_one_pane_at_a_time() {
        const h = openPage()
        const window = testCase.Window.window
        window.width = 500
        window.height = 600
        tryVerify(() => h.dialog.narrow)
        waitForPolish(h)
        compare(h.dialog.backText, "Encryption")
        verify(!h.dialog.page.backButton.visible)
        const row = part(h.dialog.page, "people").itemAtIndex(0)
        verify(row.stacked)
        verify(row.height > Theme.personRowHeight)
        h.dialog.openPerson(1, true)
        compare(h.dialog.backText, "People's keys")
        h.dialog.backRequested(Qt.TabFocusReason)
        tryCompare(h.dialog, "subPage", "people")
        h.dialog.backRequested(Qt.TabFocusReason)
        tryCompare(h.dialog, "subPage", "")
    }
}
