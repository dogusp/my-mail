pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import MyMail

// The keyboard never stays on what is gone (DESIGN §4.3): a button that hides itself, one that is made anew and one that is taken away
// hand it to the nearest stop, or to whom the owner says.
TestCase {
    id: testCase

    name: "KeyboardKeeper"
    width: 500
    height: 400
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            id: host

            property alias around: around
            property alias place: place
            property alias first: first
            property alias second: second
            property alias third: third
            property alias outside: outside
            property alias keeper: keeper
            property alias lines: lines
            property var names: []
            property var reasons: []
            property var pressed: []
            property bool goesAway: false

            width: 400
            height: 300
            focus: true

            Item {
                id: around

                width: 400
                height: 200

                Column {
                    id: place

                    Button {
                        id: first
                        text: "First"
                    }
                    Button {
                        id: second
                        text: "Second"
                        onClicked: {
                            visible = false
                            if (host.goesAway)
                                outside.forceActiveFocus(Qt.TabFocusReason)
                        }
                    }
                    Button {
                        id: third
                        text: "Third"
                        onClicked: host.pressed = host.pressed.concat(["third"])
                    }
                    Repeater {
                        id: lines

                        model: host.names

                        Row {
                            id: line

                            required property string modelData
                            readonly property alias button: button

                            Button {
                                id: button
                                text: line.modelData
                            }
                        }
                    }
                }
            }
            Button {
                id: outside

                y: 250
                text: "Outside"
            }
            KeyboardKeeper {
                id: keeper

                place: place
                onLeft: (reason) => host.reasons = host.reasons.concat([reason])
            }
        }
    }

    Component {
        id: popupComponent

        Item {
            property alias opener: opener
            property alias panel: panel
            property alias gone: gone
            property alias other: other

            width: 400
            height: 300

            Button { id: opener; text: "Open" }
            PickerPopup {
                id: panel

                parent: opener
                name: "Panel"
                initialFocusItem: gone

                contentItem: Column {
                    Button { id: gone; text: "Gone" }
                    Button { id: other; text: "Other" }
                }
            }
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop/)
    }

    function make(changes: var): var {
        const host = createTemporaryObject(hostComponent, testCase, changes ?? {})
        verify(host)
        waitForRendering(host)
        return host
    }

    // What has no keyboard any more has no second turn either: two turns of the event loop, and then some.
    function settle() {
        wait(50)
    }

    function test_a_button_that_hides_itself_hands_the_keyboard_on() {
        const host = make()
        host.second.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryCompare(host.third, "activeFocus", true)
        verify(host.third.visualFocus, "and it is seen")
        verify(!host.second.visible)
        compare(host.reasons, [])
        // The second press of a quick pair was meant for what is gone.
        keyClick(Qt.Key_Space)
        settle()
        compare(host.pressed, [])
        wait(host.third.hold.gap + 20)
        keyClick(Qt.Key_Space)
        tryCompare(host, "pressed", ["third"])
    }

    function test_the_last_one_hands_it_back() {
        const host = make()
        host.third.forceActiveFocus(Qt.TabFocusReason)
        host.third.visible = false
        tryCompare(host.second, "activeFocus", true)
    }

    function test_a_line_that_is_made_anew_has_it_again() {
        const host = make({ names: ["a", "b", "c"] })
        host.lines.itemAt(1).button.forceActiveFocus(Qt.TabFocusReason)
        const before = host.lines.itemAt(1).button
        verify(before.activeFocus)
        host.names = ["a", "B", "c"]
        tryVerify(() => host.lines.itemAt(1).button.activeFocus)
        compare(host.lines.itemAt(1).button.text, "B")
        compare(host.reasons, [])
    }

    function test_the_last_line_that_is_taken_away_leaves_it_to_the_one_before() {
        const host = make({ names: ["a", "b"] })
        host.lines.itemAt(1).button.forceActiveFocus(Qt.TabFocusReason)
        host.names = ["a"]
        tryVerify(() => host.lines.itemAt(0).button.activeFocus)
        host.names = []
        tryCompare(host.third, "activeFocus", true)
    }

    function test_nothing_is_left_to_go_to() {
        const host = make()
        host.first.visible = false
        host.third.visible = false
        host.second.forceActiveFocus(Qt.BacktabFocusReason)
        host.second.visible = false
        tryCompare(host, "reasons", [Qt.BacktabFocusReason])
        settle()
        compare(host.reasons.length, 1, "said once")
    }

    function test_the_owner_has_one_place_for_all() {
        const host = make()
        host.keeper.nearby = false
        host.second.forceActiveFocus(Qt.TabFocusReason)
        host.second.visible = false
        tryCompare(host, "reasons", [Qt.TabFocusReason])
        verify(!host.first.activeFocus && !host.third.activeFocus)
    }

    function test_whoever_moves_it_comes_first() {
        const host = make({ goesAway: true })
        host.second.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryCompare(host.outside, "activeFocus", true)
        settle()
        verify(host.outside.activeFocus)
        compare(host.reasons, [])
        // It is no concern of the keeper's any more.
        host.third.visible = false
        settle()
        verify(host.outside.activeFocus)
        compare(host.reasons, [])
    }

    function test_what_went_while_all_was_put_away() {
        const host = make()
        host.second.forceActiveFocus(Qt.TabFocusReason)
        host.around.visible = false
        settle()
        compare(host.reasons, [], "it is only put away")
        host.around.visible = true
        settle()
        verify(host.second.activeFocus, "nothing went")
        host.around.visible = false
        host.second.visible = false
        settle()
        compare(host.reasons, [])
        host.around.visible = true
        tryCompare(host.third, "activeFocus", true)
    }

    function openPanel(): var {
        const host = createTemporaryObject(popupComponent, testCase)
        host.opener.forceActiveFocus(Qt.TabFocusReason)
        host.panel.openedFromKeyboard = true
        host.panel.remember(testCase.Window.window)
        host.panel.open()
        tryCompare(host.panel, "opened", true)
        verify(host.gone.activeFocus)
        return host
    }

    function test_a_panel_hands_it_on_inside() {
        const host = openPanel()
        host.gone.visible = false
        tryCompare(host.other, "activeFocus", true)
        verify(host.panel.visible)
    }

    // What chose something goes, and the panel with it: what is still fading away is given nothing.
    function test_a_panel_that_closes_is_given_nothing() {
        const host = openPanel()
        host.gone.visible = false
        host.panel.close()
        let entered = false
        host.other.activeFocusChanged.connect(() => entered = true)
        tryCompare(host.panel, "visible", false)
        settle()
        verify(!entered)
        verify(host.opener.activeFocus)
    }

    function test_another_one_that_goes_moves_nothing() {
        const host = make({ names: ["a", "b"] })
        host.first.forceActiveFocus(Qt.TabFocusReason)
        host.names = ["b"]
        host.second.visible = false
        settle()
        verify(host.first.activeFocus)
        compare(host.reasons, [])
    }
}
