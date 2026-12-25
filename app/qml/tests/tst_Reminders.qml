import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The reminders that came while my-mail was closed (DESIGN §3.28), in one list.
TestCase {
    id: testCase

    name: "Reminders"
    width: 700
    height: 500
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            property alias reminders: reminders
            property alias panel: panel
            property alias under: under
            property int lefts: 0

            focus: true

            Core.Reminders { id: reminders }
            Button {
                id: under

                focus: true
                text: "Under"
            }
            RemindersPanel {
                id: panel

                x: Theme.space12
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.space12
                reminders: reminders
                onFinished: parent.lefts += 1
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
    function make(size: var): var {
        const host = createTemporaryObject(hostComponent, testCase, size ?? { width: 700, height: 500 })
        host.forceActiveFocus()
        return host
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function test_the_list() {
        const host = make()
        verify(!host.panel.visible)
        host.reminders.fill()
        verify(host.panel.visible)
        waitForRendering(host)
        compare(host.panel.width, Theme.remindersWidth)
        // It takes the keyboard from nobody.
        verify(host.under.activeFocus)
        compare(part(host.panel, "remindersTitle").text, "3 reminders came while my-mail was closed")
        const row = part(host.panel, "reminder0")
        compare(row.Accessible.name, "Platform stand-up, Now, until 10:15")
        verify(!part(host.panel, "reminderJoin1").visible)
        mouseClick(part(host.panel, "reminderJoin0"))
        compare(host.reminders.calls, ["join 0"])
        verify(host.panel.visible)
    }

    // What the user asked for in the notification takes the place of the other list, and is read out too.
    function test_the_ones_that_are_left() {
        const host = make()
        host.reminders.fill()
        waitForRendering(host)
        host.reminders.fillMore()
        waitForRendering(host)
        verify(host.panel.visible)
        compare(host.panel.kind, "more")
        compare(part(host.panel, "remindersTitle").text, "2 more reminders")
        compare(part(host.panel, "remindersList").Accessible.name, "2 more reminders")
        compare(part(host.panel, "remindersList").count, 2)
        compare(part(host.panel, "reminder0").Accessible.name, "Call with Ann, Today, 11:00")
        mouseClick(part(host.panel, "remindersGotIt"))
        compare(host.reminders.calls, ["gotIt"])
        verify(!host.panel.visible)
    }

    function test_the_ways_out_data() {
        return [
            { tag: "got it", button: "remindersGotIt", key: Qt.Key_Return, call: "gotIt" },
            { tag: "the day", button: "remindersShowDay", key: Qt.Key_Return, call: "showDay" },
            { tag: "escape", button: "remindersShowDay", key: Qt.Key_Escape, call: "gotIt" }
        ]
    }
    function test_the_ways_out(data) {
        const host = make()
        host.reminders.fill()
        waitForRendering(host)
        part(host.panel, data.button).forceActiveFocus(Qt.TabFocusReason)
        keyClick(data.key)
        tryCompare(host.reminders, "calls", [data.call])
        verify(!host.panel.visible)
        compare(host.lefts, 1)
    }

    function test_the_pointer_leaves_the_keyboard_where_it_is() {
        const host = make()
        host.reminders.fill()
        waitForRendering(host)
        const gotIt = part(host.panel, "remindersGotIt")
        const focused = host.under.activeFocus
        mouseClick(gotIt)
        verify(focused)
        verify(!host.panel.visible)
    }

    // Many of them, in a small window: the list scrolls, the buttons stay.
    function test_many_in_a_small_window() {
        const host = make({ width: 340, height: 260 })
        host.reminders.fill()
        host.reminders.rows = Array.from({ length: 12 }, (_, at) => Object.assign({}, host.reminders.rows[0], { title: "Meeting " + at }))
        waitForRendering(host)
        compare(host.panel.width, 340 - 2 * Theme.space12)
        verify(host.panel.y >= Theme.space12)
        const list = part(host.panel, "remindersList")
        verify(list.interactive)
        const gotIt = part(host.panel, "remindersGotIt")
        verify(gotIt.mapToItem(host, 0, gotIt.height).y <= host.height - Theme.space12)
        verify(list.y + list.height <= gotIt.mapToItem(host.panel, 0, 0).y)
    }
}
