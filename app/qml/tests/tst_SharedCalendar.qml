import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Opening a colleague's calendar (DESIGN §3.27), step by step.
TestCase {
    id: testCase

    name: "SharedCalendar"
    width: 700
    height: 480
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            property alias shared: shared
            property alias dialog: dialog

            focus: true

            Core.SharedCalendar { id: shared }
            SharedCalendarDialog {
                id: dialog

                shared: shared
            }
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop/)
    }
    function cleanupTestCase() {
        Session.reset()
    }
    function make(state: string): var {
        const host = createTemporaryObject(hostComponent, testCase, { width: 700, height: 480 })
        host.shared.show(state)
        tryCompare(host.dialog, "opened", true)
        host.shared.calls = []
        return host
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function write(text: string) {
        for (const letter of text)
            keyClick(letter)
    }

    function test_the_question() {
        const host = make("form")
        compare(host.dialog.title, "Open a shared calendar")
        compare(host.dialog.width, Theme.questionLarge)
        const input = host.dialog.input
        tryCompare(input, "activeFocus", true)
        verify(!part(host.dialog, "sharedAccount").visible)
        verify(!part(host.dialog, "sharedOpen").enabled)
        write("priya")
        const list = host.dialog.completion
        tryCompare(list, "visible", true)
        compare(list.lineCount, 3)
        // The company's directory is one line more for the keys, and answers in its place.
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        compare(list.marked, 2)
        keyClick(Qt.Key_Return)
        compare(host.shared.calls, ["accept 2"])
        compare(list.current.name, "Searching example.com…")
        verify(input.activeFocus)
        // Until it does, Enter opens nothing.
        keyClick(Qt.Key_Return)
        compare(host.shared.calls, ["accept 2"])
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        compare(host.shared.calls, ["accept 2", "accept 0"])
        compare(input.text, "priya.nair@work.example.com")
        verify(input.activeFocus)
        tryCompare(list, "visible", false)
        // Escape puts the suggestions away first, then the dialog.
        input.selectAll()
        write("tom")
        tryCompare(list, "visible", true)
        keyClick(Qt.Key_Escape)
        tryCompare(list, "visible", false)
        verify(host.dialog.visible)
        keyClick(Qt.Key_Escape)
        tryCompare(host.dialog, "visible", false)
        compare(host.shared.calls.slice(-1), ["close"])
    }

    // What is typed goes to the company's directory only when its line is chosen.
    function test_enter_never_asks_the_directory_by_itself() {
        const host = make("form")
        tryCompare(host.dialog.input, "activeFocus", true)
        write("nobody")
        const list = host.dialog.completion
        tryCompare(list, "visible", true)
        compare(list.lineCount, 1)
        verify(!list.takes)
        keyClick(Qt.Key_Return)
        compare(host.shared.calls, ["open nobody"])
        keyClick(Qt.Key_Down)
        verify(list.takes)
        keyClick(Qt.Key_Return)
        compare(host.shared.calls.slice(-1), ["accept 0"])
        // With the pointer, too.
        host.dialog.input.selectAll()
        write("tomas")
        wait(0)
        mouseClick(part(list, "suggestion0"))
        compare(host.shared.calls.slice(-1), ["accept 0"])
        compare(host.shared.get(0).kind, "searching")
        // A line that is only read takes no click.
        mouseClick(part(list, "suggestion0"))
        compare(host.shared.calls.filter(call => call === "accept 0").length, 2)
    }

    function test_while_the_server_is_asked() {
        const host = make("form")
        const asking = part(host.dialog, "sharedAsking")
        verify(!asking.visible)
        host.shared.waitingText = "Waiting for Microsoft…"
        verify(asking.visible)
        compare(asking.text, "Waiting for Microsoft…")
        verify(host.dialog.input.activeFocus)
    }

    function test_it_opens_as_it_was_asked_for() {
        const host = createTemporaryObject(hostComponent, testCase, { width: 700, height: 480 })
        verify(!host.dialog.visible)
        for (const byKeyboard of [false, true]) {
            host.shared.byKeyboard = byKeyboard
            host.shared.show("form")
            tryCompare(host.dialog, "opened", true)
            compare(host.dialog.keyboardFocus, byKeyboard)
            host.shared.close()
            tryCompare(host.dialog, "visible", false)
        }
    }

    // While it fades away it says what it said.
    function test_a_step_stays_until_the_dialog_is_gone() {
        const host = make("refused")
        host.shared.state = ""
        compare(host.dialog.title, "That calendar can't be opened")
        verify(part(host.dialog, "sharedAnswers").visible)
        tryCompare(host.dialog, "visible", false)
    }

    function test_two_accounts() {
        const host = make("form")
        host.shared.accounts = ["Work · alex@example.com", "Studio · alex@example.org"]
        const account = part(host.dialog, "sharedAccount")
        tryCompare(account, "visible", true)
        account.chosen(1)
        compare(host.shared.calls, ["setAccount 1"])
    }

    Component { id: fieldSpy; SignalSpy { signalName: "announced" } }

    function test_an_address_without_its_end() {
        const host = make("form")
        host.shared.setAddress("paul.novak")
        host.shared.open()
        const field = part(host.dialog, "sharedWhose")
        compare(field.problem, "The end is missing: it looks like name@example.com.")
        compare(host.dialog.input.Accessible.description, field.problem)
        verify(host.dialog.visible)
        // The core says it, so the field doesn't.
        const said = createTemporaryObject(fieldSpy, testCase, { target: field })
        host.shared.problem = ""
        host.shared.problem = "The end is missing."
        wait(20)
        compare(said.count, 0)
    }

    function test_the_steps_after_it() {
        const host = make("form")
        host.shared.setAddress("mara.lindqvist@example.com")
        host.shared.clear()
        mouseClick(part(host.dialog, "sharedOpen"))
        compare(host.shared.calls, ["open mara.lindqvist@example.com"])
        compare(host.dialog.title, "Finish in your browser")
        tryCompare(host.dialog, "width", Theme.repeatPanelWidth)
        compare(part(host.dialog, "sharedWaiting").text, "Waiting for Microsoft…")
        tryVerify(() => part(host.dialog, "action-cancel").activeFocus)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.shared.calls.includes("act again"))
        verify(host.dialog.visible)
        host.shared.show("busy")
        compare(part(host.dialog, "sharedPerson").text, "Mara Lindqvist")
        const show = part(host.dialog, "action-show")
        tryVerify(() => show.activeFocus)
        // It came by itself: a press that was meant for the step before is no answer.
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(show.hold.gap + 20)
        verify(!host.shared.calls.includes("act show"))
        keyClick(Qt.Key_Return)
        tryVerify(() => host.shared.calls.includes("act show"))
        tryCompare(host.dialog, "visible", false)
        compare(host.shared.calls.slice(-1), ["act show"], "an answer is no way back")
    }

    function test_another_address_after_a_no() {
        const host = make("refused")
        compare(host.dialog.title, "That calendar can't be opened")
        tryVerify(() => part(host.dialog, "action-ask").activeFocus)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryCompare(host.shared, "calls", ["act change"])
        tryCompare(host.dialog.input, "activeFocus", true)
    }

    // Large text in a small window: Tab brings what it reaches into sight.
    function test_large_text() {
        Session.textScale = 1.5
        const host = make("form")
        host.shared.setAddress("mara.lindqvist@example.com")
        host.shared.clear()
        host.shared.accounts = ["Work · alex@example.com", "Studio · alex@example.org"]
        const sheet = part(host.dialog, "sharedSheet")
        tryCompare(sheet, "interactive", true)
        for (const name of ["sharedCancel", "sharedAccount", "sharedOpen"]) {
            const item = part(host.dialog, name)
            item.forceActiveFocus(Qt.TabFocusReason)
            const top = item.mapToItem(sheet, 0, 0).y
            verify(top >= 0 && top + item.height <= sheet.height, name)
        }
    }
}
