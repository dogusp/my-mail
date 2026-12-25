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
            property alias suggestions: suggestions
            property alias dialog: dialog

            focus: true

            Core.SharedCalendar { id: shared }
            Core.Suggestions { id: suggestions }
            SharedCalendarDialog {
                id: dialog

                shared: shared
                suggestions: suggestions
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
        // The company's directory is one line more for the keys.
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        compare(list.marked, 2)
        keyClick(Qt.Key_Return)
        compare(host.shared.calls, ["searchDirectory"])
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        compare(host.suggestions.calls.slice(-1), ["accept 0"])
        verify(input.activeFocus)
        // Escape puts the suggestions away first, then the dialog.
        input.selectAll()
        write("tom")
        tryCompare(list, "visible", true)
        host.shared.directoryText = ""
        keyClick(Qt.Key_Escape)
        tryCompare(list, "visible", false)
        verify(host.dialog.visible)
        keyClick(Qt.Key_Escape)
        tryCompare(host.dialog, "visible", false)
        compare(host.shared.calls.slice(-1), ["close"])
    }

    function test_two_accounts() {
        const host = make("form")
        host.shared.accounts = ["Work · alex@example.com", "Studio · alex@example.org"]
        const account = part(host.dialog, "sharedAccount")
        tryCompare(account, "visible", true)
        account.chosen(1)
        compare(host.shared.calls, ["setAccount 1"])
    }

    function test_an_address_without_its_end() {
        const host = make("form")
        host.shared.setAddress("paul.novak")
        host.shared.directoryText = ""
        host.shared.open()
        const field = part(host.dialog, "sharedWhose")
        compare(field.problem, "The end is missing: it looks like name@example.com.")
        compare(host.dialog.input.Accessible.description, field.problem)
        verify(host.dialog.visible)
    }

    function test_the_steps_after_it() {
        const host = make("form")
        host.shared.setAddress("mara.lindqvist@example.com")
        host.shared.directoryText = ""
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
        tryVerify(() => part(host.dialog, "action-show").activeFocus)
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
        host.shared.directoryText = ""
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
