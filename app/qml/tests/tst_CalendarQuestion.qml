pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The questions of the calendar as dialogs (DESIGN §3.29), and the answers the core hears.
TestCase {
    id: testCase

    name: "CalendarQuestion"
    width: 700
    height: 620
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            property alias question: question
            property alias ask: ask

            focus: true

            Core.CalendarQuestion { id: question }
            CalendarAsk {
                id: ask

                question: question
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
    function make(kind: string): var {
        const host = createTemporaryObject(hostComponent, testCase, { width: 700, height: 620 })
        host.question.show(kind)
        tryCompare(host.ask.dialog, "opened", true)
        return host
    }
    function part(owner: var, name: string): var {
        // What a Repeater made in a popup is found through its content.
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }

    // One sentence and two ways: Escape is the one that does nothing.
    function test_guests_may_get_a_second_invitation() {
        const host = make("again")
        const dialog = host.ask.dialog
        compare(part(dialog, "questionTitle").text, "The 4 people may get a second invitation.")
        compare(part(dialog, "questionAct").text, "Go on")
        compare(part(dialog, "questionBack").text, "Go back")
        verify(!part(dialog, "questionMessage").visible)
        keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["back"])
    }

    function test_a_meeting_is_cancelled_with_a_message() {
        const host = make("cancel")
        const dialog = host.ask.dialog
        compare(dialog.width, Theme.questionSmall)
        compare(part(dialog, "questionTitle").text, "Cancel “Design review”?")
        const field = part(dialog, "questionMessage")
        tryCompare(field, "activeFocus", true)
        compare(field.Accessible.name, "Message (optional)")
        for (const key of "Later")
            keyClick(key)
        keyClick(Qt.Key_Return)
        compare(field.text, "Later\n")
        // Tab is the way on.
        keyClick(Qt.Key_Tab)
        tryCompare(part(dialog, "questionAct"), "activeFocus", true)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        tryCompare(field, "activeFocus", true)
        keyClick(Qt.Key_Backspace)
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["act Later"])
        // The next one begins empty.
        host.question.show("cancel")
        tryCompare(dialog, "opened", true)
        compare(field.text, "")
    }

    function test_every_way_out_is_the_way_back_data(): var {
        return [{ tag: "Escape" }, { tag: "the button" }]
    }
    function test_every_way_out_is_the_way_back(data: var) {
        const host = make("losses")
        const dialog = host.ask.dialog
        if (data.tag === "Escape")
            keyClick(Qt.Key_Escape)
        else
            mouseClick(part(dialog, "questionBack"))
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["back"])
    }

    function test_the_losses_are_named() {
        const host = make("losses")
        const dialog = host.ask.dialog
        compare(dialog.width, Theme.questionLarge)
        tryCompare(part(dialog, "questionAct"), "activeFocus", true)
        const line = part(dialog, "questionLine0")
        verify(!findChild(line, "lossDay3"))
        compare(part(line, "lossTitle").Accessible.name, "4 later meetings lose what is different in them. Tue 29 December: other time, other place."
                + " Tue 12 January: its own description, Paul Novak invited. Tue 26 January: another way to join, and something else."
                + " Tue 9 February: other time")
        mouseClick(part(line, "lossMore"))
        verify(part(line, "lossDay3").visible)
        verify(!part(line, "lossMore").visible)
        mouseClick(part(dialog, "questionOther"))
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["other"])
    }

    function test_neither_way_is_chosen_at_first() {
        const host = make("who")
        const dialog = host.ask.dialog
        const cards = part(dialog, "questionCards")
        tryCompare(cards, "activeFocus", true)
        verify(!part(cards, "card-mail").Accessible.checked)
        verify(!part(cards, "card-nobody").Accessible.checked)
        verify(!part(dialog, "questionAct").enabled)
        compare(part(dialog, "questionAct").Accessible.description, "Choose one first")
        // The keys go without choosing.
        keyClick(Qt.Key_Down)
        compare(host.question.calls, [])
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        compare(host.question.calls, [])
        keyClick(Qt.Key_Space)
        compare(host.question.card, "nobody")
        verify(part(cards, "card-nobody").Accessible.checked)
        mouseClick(part(cards, "card-mail"))
        compare(host.question.card, "mail")
        mouseClick(part(dialog, "questionRemember"))
        compare(host.question.remembered, true)
        mouseClick(part(dialog, "questionAct"))
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["setCard nobody", "setCard mail", "setRemembered true", "act "])
    }

    function test_the_main_key_acts_on_any_button() {
        const host = make("losses")
        part(host.ask.dialog, "questionBack").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        tryCompare(host.ask.dialog, "visible", false)
        compare(host.question.calls, ["act "])
    }

    function test_it_fits_a_small_window_with_large_text() {
        Session.textScale = 1.5
        for (const kind of ["cancel", "losses", "who"]) {
            const host = make(kind)
            const dialog = host.ask.dialog
            verify(dialog.x >= 0 && dialog.x + dialog.width <= testCase.width, kind)
            verify(dialog.y >= 0 && dialog.y + dialog.height <= testCase.height, kind)
            const back = part(dialog, "questionBack")
            const at = back.mapToItem(dialog.contentItem, 0, back.height)
            verify(at.y <= dialog.contentItem.height + 0.5, kind)
            host.question.back()
            tryCompare(dialog, "visible", false)
            host.destroy()
        }
    }
}
