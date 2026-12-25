import QtQuick
import QtTest
import MyMail

// Two parts beside each other, or one after the other in a narrow window (DESIGN §3.44).
TestCase {
    id: testCase

    name: "PaneSteps"
    width: 800
    height: 400
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            id: host

            property alias steps: steps
            property alias first: first
            property alias button: button
            property alias second: second
            property var calls: []
            property bool held: false
            property int hidden: 0

            width: 700
            height: 300

            PaneSteps {
                id: steps

                narrow: host.width < 500
                area: host
                secondPart: second
                onSecond: host.held
                onSecondEntered: (reason) => {
                    host.calls = host.calls.concat(["second"])
                    second.forceActiveFocus(reason)
                }
                onFirstEntered: (reason) => {
                    host.calls = host.calls.concat(["first"])
                    first.forceActiveFocus(reason)
                }
            }
            Row {
                Column {
                    visible: steps.firstShown

                    Button { id: first; text: "First" }
                    Button { id: button; text: "Another" }
                }
                Button {
                    id: second

                    visible: steps.secondShown
                    text: "Second"
                    onVisibleChanged: if (!visible) ++host.hidden
                }
            }
        }
    }

    function make(width: real): var {
        return createTemporaryObject(hostComponent, testCase, { width: width })
    }

    function test_wide_both_are_there() {
        const host = make(700)
        verify(host.first.visible && host.second.visible)
        host.first.forceActiveFocus(Qt.TabFocusReason)
        host.steps.open(host.first, Qt.TabFocusReason)
        verify(host.first.visible && host.second.visible && host.second.activeFocus)
        verify(!host.steps.canGoBack && !host.steps.back(Qt.TabFocusReason))
        verify(host.second.activeFocus, "nothing to go back from")
    }

    function test_narrow_one_after_the_other_data() {
        return [{ tag: "keyboard", reason: Qt.TabFocusReason, ring: true },
                { tag: "pointer", reason: Qt.OtherFocusReason, ring: false }]
    }

    function test_narrow_one_after_the_other(data) {
        const host = make(400)
        verify(host.first.visible && !host.second.visible)
        host.button.forceActiveFocus(data.reason)
        host.steps.open(host.button, data.reason)
        verify(!host.first.visible && host.second.visible && host.second.activeFocus)
        compare(host.second.visualFocus, data.ring)
        verify(host.steps.back(data.reason))
        verify(host.button.activeFocus && !host.second.visible, "to what it was opened from")
        compare(host.button.visualFocus, data.ring)
        compare(host.calls, ["second"])
    }

    function test_what_led_there_is_gone() {
        const host = make(400)
        host.steps.open(host.button, Qt.TabFocusReason)
        host.button.enabled = false
        verify(host.steps.back(Qt.TabFocusReason))
        compare(host.calls, ["second", "first"])
        verify(host.first.activeFocus)
        // Without anything that led there, too.
        host.steps.open(null, Qt.TabFocusReason)
        host.steps.back(Qt.TabFocusReason)
        verify(host.first.activeFocus)
    }

    function test_shown_at_once_the_keyboard_stays() {
        const host = make(400)
        host.first.forceActiveFocus()
        host.steps.show()
        verify(host.steps.canGoBack && host.second.visible)
        compare(host.calls, [])
        host.steps.reset()
        verify(host.first.visible && !host.steps.opened)
        compare(host.calls, [])
    }

    // The part with the keyboard is the one that stays.
    function test_getting_narrow_and_wide_data() {
        return [{ tag: "in the first", second: false }, { tag: "in the second", second: true }]
    }

    function test_getting_narrow_and_wide(data) {
        const host = make(700)
        const own = data.second ? host.second : host.first
        own.forceActiveFocus(Qt.TabFocusReason)
        host.width = 400
        compare(host.first.visible, !data.second)
        compare(host.second.visible, data.second)
        verify(own.activeFocus)
        host.width = 700
        verify(host.first.visible && host.second.visible && own.activeFocus)
        verify(!host.steps.opened, "narrow again, it is asked again")
    }

    // What lies over them has the keyboard (a menu, a card): the part it was in stays.
    function test_the_keyboard_is_over_them_data() {
        return [{ tag: "from the first", second: false }, { tag: "from the second", second: true }]
    }

    function test_the_keyboard_is_over_them(data) {
        const host = make(700)
        ;(data.second ? host.second : host.first).forceActiveFocus(Qt.TabFocusReason)
        host.hidden = 0
        const over = createTemporaryObject(overComponent, testCase)
        over.forceActiveFocus()
        for (const width of [400, 700, 400]) {
            host.width = width
            compare(host.second.visible, data.second || width === 700)
            compare(host.first.visible, !data.second || width === 700)
            verify(over.activeFocus)
        }
        if (data.second)
            compare(host.hidden, 0, "not for a moment either")
        // One went back meanwhile: the first is asked for.
        host.steps.reset()
        host.width = 700
        host.width = 400
        verify(host.first.visible)
    }

    // What lies over them was opened from the second with the pointer, which leaves the keyboard where it was.
    function test_something_of_the_second_is_open() {
        const host = make(700)
        host.first.forceActiveFocus(Qt.TabFocusReason)
        host.held = true
        host.width = 400
        verify(host.second.visible && !host.first.visible)
    }

    Component {
        id: overComponent

        Item {}
    }
}
