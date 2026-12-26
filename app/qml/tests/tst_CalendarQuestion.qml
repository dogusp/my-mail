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
        tryCompare(host.ask.dialog, "settled", true)
        return host
    }
    function part(owner: var, name: string): var {
        // What a Repeater made in a popup is found through its content.
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }

    // A form that is sent is asked about in its own window, and nowhere else.
    function test_a_form_s_question_stands_in_its_own_window() {
        const host = createTemporaryObject(hostComponent, testCase, { width: 700, height: 620 })
        host.question.owner = "5"
        host.question.show("cancel")
        waitForRendering(host)
        verify(!host.ask.engaged)
        compare(host.question.calls, [])
        host.ask.owner = "5"
        host.question.show("cancel")
        tryCompare(host.ask.dialog, "opened", true)
        // The calendar's next one takes it away and answers nothing.
        host.question.owner = ""
        host.question.show("cancel")
        tryCompare(host.ask.dialog, "visible", false)
        compare(host.question.calls, [])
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

    // The core asks again at once, while the first question still fades away: the new number stands there, what was written too, and a
    // second Enter agrees to nothing.
    function test_a_question_that_comes_again_begins_at_the_way_back() {
        const host = make("cancel")
        const dialog = host.ask.dialog
        const field = part(dialog, "questionMessage")
        tryCompare(field, "activeFocus", true)
        for (const key of "Later")
            keyClick(key)
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        host.question.show("cancelAgain")
        tryCompare(dialog, "opened", true)
        tryCompare(part(dialog, "questionBack"), "activeFocus", true)
        compare(field.text, "Later")
        compare(host.question.calls, ["act Later"])
        keyClick(Qt.Key_Return)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["act Later", "back"])
    }

    // The next question waited, and stands where the one before was: the rest of a double click, or a key that is still held, answers
    // nothing.
    function test_the_next_question_takes_no_answer_at_once_data(): var {
        return [{ tag: "the mouse", name: "questionAct", press: (button) => mouseClick(button), call: "act " },
                { tag: "Enter", name: "questionAct", press: (button) => { button.forceActiveFocus(Qt.TabFocusReason); keyClick(Qt.Key_Return) }, call: "act " },
                { tag: "Ctrl+Enter", name: "questionAct", press: () => keyClick(Qt.Key_Return, Qt.ControlModifier), call: "act " },
                { tag: "the button beside it", name: "questionOther", press: (button) => mouseClick(button), call: "other" }]
    }
    function test_the_next_question_takes_no_answer_at_once(data: var) {
        const host = make("again")
        const dialog = host.ask.dialog
        mouseClick(part(dialog, "questionAct"))
        compare(host.question.calls, ["act "])
        host.question.show("losses")
        verify(!dialog.settled)
        tryCompare(dialog, "opened", true)
        const button = part(dialog, data.name)
        waitForRendering(dialog.contentItem)
        // However slow this machine is, the time is not over yet.
        dialog.begin()
        data.press(button)
        compare(host.question.calls, ["act "])
        verify(dialog.opened)
        tryCompare(dialog, "settled", true)
        data.press(button)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["act ", data.call])
    }

    // The way back changes nothing, and is there at once.
    function test_the_way_back_is_there_at_once() {
        const host = make("again")
        host.question.show("cancel")
        verify(!host.ask.dialog.settled)
        tryCompare(host.ask.dialog, "opened", true)
        host.ask.dialog.begin()
        mouseClick(part(host.ask.dialog, "questionBack"))
        tryCompare(host.ask.dialog, "visible", false)
        compare(host.question.calls, ["back"])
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

    // A key pressed right after `Esc` asks something new: the old question is over by then, and its fade closes nothing.
    function test_a_question_right_after_the_way_back_data(): var {
        return [{ tag: "a dialog", first: "losses", next: "cancel" }, { tag: "the menu", first: "which", next: "cancel" },
                { tag: "a dialog, then the menu", first: "losses", next: "which" }]
    }
    function test_a_question_right_after_the_way_back(data: var) {
        const host = createTemporaryObject(hostComponent, testCase, { width: 700, height: 620 })
        const shownFor = (kind) => kind === "which" ? host.ask.menu : host.ask.dialog
        host.question.show(data.first)
        tryCompare(shownFor(data.first), "opened", true)
        keyClick(Qt.Key_Escape)
        compare(host.question.calls, ["back"])
        host.question.show(data.next)
        const next = shownFor(data.next)
        tryCompare(next, "opened", true)
        wait(2 * Theme.fadeNormal + 50)
        verify(next.opened)
        compare(host.question.calls, ["back"])
        keyClick(Qt.Key_Escape)
        tryCompare(next, "visible", false)
        compare(host.question.calls, ["back", "back"])
    }

    // The core had one waiting: it comes as the first goes.
    function test_the_question_that_waited_comes_at_the_way_back() {
        const host = make("losses")
        const next = () => {
            if (host.question.kind === "" && host.question.calls.length === 1)
                host.question.show("cancel")
        }
        host.question.serialChanged.connect(next)
        keyClick(Qt.Key_Escape)
        host.question.serialChanged.disconnect(next)
        wait(2 * Theme.fadeNormal + 50)
        verify(host.ask.dialog.opened)
        compare(host.ask.dialog.title, "Cancel “Design review”?")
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

    // After a series was cut its days lead to their meetings; what Microsoft did stands under words of its own.
    function test_what_happened_while_a_series_was_cut() {
        const host = make("since")
        const dialog = host.ask.dialog
        compare(dialog.width, Theme.questionLarge)
        tryCompare(part(dialog, "questionAct"), "activeFocus", true)
        compare(part(dialog, "questionAct").text, "Show the new series")
        compare(part(dialog, "questionBack").text, "Got it")
        const off = part(dialog, "questionLine1")
        compare(part(off, "lossTitle").Accessible.name, "4 meetings were called off, but are in the new series. Tue 12 January. Tue 26 January. Tue 9 February."
                + " Tue 23 February")
        verify(!findChild(off, "lossDayLink3"))
        verify(!part(off, "lossAbove").visible)
        // Without a meeting to open there is no link.
        verify(!part(dialog, "questionLine0").loss.opens)
        verify(!part(part(dialog, "questionLine0"), "lossAct").visible)
        const back = part(dialog, "questionLine5")
        const above = part(back, "lossAbove")
        verify(above.visible && above.y + above.height < part(back, "lossTitle").mapToItem(back, 0, 0).y)
        compare(above.Accessible.name, "Microsoft changed earlier meetings too:")
        // The keyboard comes to a day below, and it comes into sight.
        const middle = part(dialog, "questionMiddle")
        verify(middle.interactive)
        const day = part(part(dialog, "questionLine6"), "lossDayLink0")
        compare(day.Accessible.name, "Tue 1 December")
        compare(day.Accessible.description, "Its own title and time are gone. Open it to change it again.")
        day.forceActiveFocus(Qt.TabFocusReason)
        const y = day.mapToItem(middle, 0, 0).y
        verify(y >= 0 && y + day.height <= middle.height + 1, y)
        const first = part(off, "lossDayLink0")
        first.forceActiveFocus(Qt.BacktabFocusReason)
        verify(first.mapToItem(middle, 0, 0).y >= 0)
        keyClick(Qt.Key_Space)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["openDay 1 0"])
    }

    // "Show all" goes when it is pressed: the first day of the rest has the keyboard.
    function test_all_days_by_keyboard() {
        const host = make("losses")
        const dialog = host.ask.dialog
        const line = part(dialog, "questionLine0")
        line.loss = Object.assign({}, line.loss, { opens: true })
        const more = part(line, "lossMore")
        more.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => findChild(line, "lossDayLink3")?.activeFocus ?? false)
        verify(!more.visible)
    }

    function test_the_button_of_a_line() {
        const host = make("since")
        const button = part(part(host.ask.dialog, "questionLine1"), "lossAct")
        compare(button.text, "Cancel them there…")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryCompare(host.ask.dialog, "visible", false)
        compare(host.question.calls, ["actLine 1"])
    }

    // Nothing brings back what goes too: the way back has the keyboard.
    function test_others_that_go_too_are_not_let_go_by_a_second_press() {
        const host = make("goesWith")
        const dialog = host.ask.dialog
        compare(dialog.width, Theme.questionSmall)
        tryCompare(part(dialog, "questionBack"), "activeFocus", true)
        verify(part(dialog, "questionAct").destructive)
        keyClick(Qt.Key_Space)
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["back"])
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
        const why = part(dialog, "questionWhyNot")
        verify(why.visible && why.opacity === 1, "it stands there, for everybody")
        compare(why.text, "Choose one first")
        const height = dialog.height
        // The keys go without choosing.
        keyClick(Qt.Key_Down)
        compare(host.question.calls, [])
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        compare(host.question.calls, [])
        keyClick(Qt.Key_Space)
        compare(host.question.card, "nobody")
        compare(why.opacity, 0)
        verify(why.Accessible.ignored)
        compare(dialog.height, height, "nothing moves under the pointer")
        verify(part(cards, "card-nobody").Accessible.checked)
        mouseClick(part(cards, "card-mail"))
        compare(host.question.card, "mail")
        mouseClick(part(dialog, "questionRemember"))
        compare(host.question.remembered, true)
        mouseClick(part(dialog, "questionAct"))
        tryCompare(dialog, "visible", false)
        compare(host.question.calls, ["setCard nobody", "setCard mail", "setRemembered true", "act "])
    }

    // What one question said of its button is nothing the next one says.
    function test_a_reason_goes_with_its_question() {
        const host = make("who")
        const why = part(host.ask.dialog, "questionWhyNot")
        compare(why.said, "Choose one first")
        host.question.show("losses")
        tryCompare(why, "said", "")
        host.question.show("who")
        tryCompare(why, "said", "Choose one first")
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
