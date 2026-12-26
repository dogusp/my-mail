import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The Outbox (DESIGN §3.8): what waits, what needs the user, and what can be done about it
// (ARCHITECTURE §9.7).
TestCase {
    id: testCase

    name: "Outbox"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Row {
            property alias outbox: outbox
            property alias list: list
            property alias message: message

            Core.Outbox { id: outbox }
            OutboxList {
                id: list

                width: 366
                height: 600
                outbox: outbox
            }
            OutboxMessage {
                id: message

                width: 600
                height: 600
                outbox: outbox
            }
        }
    }

    function make(): var {
        const host = createTemporaryObject(hostComponent, testCase)
        host.outbox.fill()
        verify(waitForPolish(testCase.Window.window))
        return host
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function test_the_list() {
        const host = make()
        compare(part(host.list, "outboxCount").text, "4 messages")
        compare(part(part(host.list, "outboxRow0"), "outboxHeading").text, "Needs you")
        verify(!part(part(host.list, "outboxRow1"), "outboxHeading").visible)
        compare(part(part(host.list, "outboxRow2"), "outboxHeading").text, "Goes by itself")
        const icons = ["warning", "error", "offline", "clock"]
        icons.forEach((icon, row) => compare(part(part(host.list, "outboxRow" + row), "outboxIcon").glyph, icon))
        compare(part(part(host.list, "outboxRow1"), "outboxState").color, Theme.negative)
        verify(part(host.list, "outboxRow0").Accessible.name.startsWith("Tom Becker. Offer for the workshop."))
    }

    function test_the_keys() {
        const host = make()
        const rows = part(host.list, "outboxRows")
        rows.forceActiveFocus(Qt.TabFocusReason)
        // Nothing is chosen yet: nothing to do.
        keyClick(Qt.Key_Delete)
        compare(host.outbox.calls, [])
        keyClick(Qt.Key_Down)
        compare(host.outbox.currentRow, 0)
        verify(part(host.list, "outboxRow0").focusShown)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Down)
        compare(host.outbox.currentRow, 3)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Delete)
        compare(host.outbox.calls, ["selectRow 0", "selectRow 3", "selectRow 0", "act edit", "act delete"])
    }

    function test_escape_leaves_for_the_list() {
        const host = make()
        host.outbox.selectRow(0)
        const left = createTemporaryObject(spyComponent, testCase, { target: host.message })
        for (const name of ["outboxEdit", "outboxMore", "outboxAction0"]) {
            left.clear()
            part(host.message, name).forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Escape)
            compare(left.count, 1, name)
        }
    }

    Component {
        id: spyComponent

        SignalSpy { signalName: "leaveRequested" }
    }

    function test_the_pointer() {
        const host = make()
        const row = part(host.list, "outboxRow2")
        mouseClick(row, 100, row.height - 20)
        compare(host.outbox.currentRow, 2)
        verify(!row.focusShown)
        wait(600)
        mouseDoubleClickSequence(row, 100, row.height - 20)
        verify(host.outbox.calls.includes("act edit"))
    }

    function test_a_message_data() {
        return [
            { tag: "unsure", row: 0, icon: "warning", actions: 3, primary: true },
            { tag: "failed", row: 1, icon: "error", actions: 2, primary: true },
            { tag: "offline", row: 2, icon: "offline", actions: 0 },
            { tag: "files", row: 3, icon: "clock", actions: 1, primary: false }]
    }

    function test_a_message(data) {
        const host = make()
        verify(part(host.message, "outboxNothing").visible)
        host.outbox.selectRow(data.row)
        verify(!part(host.message, "outboxNothing").visible)
        compare(part(host.message, "outboxCardIcon").glyph, data.icon)
        compare(part(host.message, "outboxProgress").visible, data.tag === "files")
        compare(part(host.message, "outboxMore").visible, data.actions > 0)
        verify(waitForPolish(testCase.Window.window))
        for (let at = 0; at < data.actions; ++at) {
            const button = part(host.message, "outboxAction" + at)
            compare(button.primary, at === 0 && data.primary)
            mouseClick(button)
            compare(host.outbox.calls[host.outbox.calls.length - 1], "act " + host.outbox.actions[at])
        }
        verify(part(host.message, "outboxBody").text.startsWith("Hi,"))
        mouseClick(part(host.message, "outboxEdit"))
        mouseClick(part(host.message, "outboxDelete"))
        compare(host.outbox.calls.slice(-2), ["act edit", "act delete"])
    }

    // A mail about a meeting was written by nobody: it is sent or deleted, and never a draft again.
    function test_a_mail_about_a_meeting() {
        const host = make()
        host.outbox.selectRow(0)
        host.outbox.canEdit = false
        verify(!part(host.message, "outboxEdit").visible)
        host.message.focusPane(Qt.TabFocusReason)
        const remove = part(host.message, "outboxDelete")
        verify(remove.visible && remove.activeFocus)
        // The Enter that opened it, pressed twice, deletes nothing.
        const before = host.outbox.calls.length
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(remove.hold.gap + 20)
        compare(host.outbox.calls.length, before)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.outbox.calls.length === before + 1)
        compare(host.outbox.calls.slice(-1), ["act delete"])
        mouseClick(remove)
        compare(host.outbox.calls.slice(-1), ["act delete"])
        host.outbox.canEdit = true
        host.message.focusPane(Qt.TabFocusReason)
        verify(part(host.message, "outboxEdit").activeFocus)
    }

    function test_the_more_menu() {
        const host = make()
        host.outbox.selectRow(0)
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(host.message, "outboxMore"))
        const menu = part(host.message, "outboxMoreMenu")
        tryCompare(menu, "opened", true)
        compare(menu.count, 3)
        menu.itemAt(1).triggered()
        compare(host.outbox.calls.slice(-1), ["act again"])
    }

    // A message that is higher than its place is a stop of its own.
    function test_a_long_message_is_read_with_the_keys() {
        const host = make()
        host.outbox.selectRow(0)
        host.outbox.bodyText = "A line of it.\n".repeat(200)
        const scroller = part(host.message, "outboxScroller")
        tryCompare(scroller, "focusPolicy", Qt.TabFocus)
        scroller.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(scroller.view.contentY, scroller.view.height - Theme.space40)
        keyClick(Qt.Key_End)
        compare(scroller.view.contentY, scroller.view.contentHeight - scroller.view.height)
        host.outbox.subject = "Another one"
        compare(scroller.view.contentY, 0, "another message starts at its top")
    }

    function test_a_sign_in() {
        const host = make()
        host.outbox.setProperty(1, "kind", "sign-in")
        host.outbox.selectRow(1)
        compare(part(host.message, "outboxProblem").text, "Work needs you to sign in again")
        compare(part(host.message, "outboxCardIcon").glyph, "error")
    }

    function test_our_key_is_unlocked_in_the_card() {
        const host = make()
        host.outbox.setProperty(1, "kind", "sign-in")
        host.outbox.selectRow(1)
        const form = part(host.message, "outboxUnlock")
        verify(!form.visible)
        host.outbox.passphrasePiece = "1"
        host.outbox.asksPassphrase = true
        verify(form.visible)
        const field = part(form, "messagePassphrase")
        field.input.forceActiveFocus()
        for (const letter of "abc")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        compare(host.outbox.calls.slice(-1), ["unlock 3 false"])
        host.outbox.passphrasePiece = "2"
        host.outbox.unlocking = true
        compare(field.text, "")
        host.outbox.unlocking = false
        host.outbox.passphraseProblem = "That isn't the passphrase of this key."
        compare(field.problem, "That isn't the passphrase of this key.")
    }
}
