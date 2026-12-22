import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The next-meeting card (DESIGN §3.15) in the states of the board.
TestCase {
    id: testCase

    name: "NextMeeting"
    width: 400
    height: 300
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Rectangle {
            property alias next: next
            property alias card: card

            width: 240
            height: 200
            color: Theme.window

            Core.NextMeeting { id: next }
            NextMeetingCard {
                id: card

                width: parent.width
                nextMeeting: next
            }
        }
    }

    function make(state: string): var {
        const host = createTemporaryObject(hostComponent, testCase)
        host.next.show(state)
        waitForRendering(host)
        return host
    }

    function part(host: var, name: string): var {
        const found = findChild(host, name)
        verify(found, name)
        return found
    }

    function test_states_data() {
        return [
            { tag: "soon", lines: 3, join: true },
            { tag: "now", lines: 3, join: true },
            { tag: "room", lines: 3, join: false },
            { tag: "overlap", lines: 4, join: false },
            { tag: "all-day", lines: 1, join: false },
            { tag: "rest", lines: 1, join: false },
            { tag: "tomorrow", lines: 3, join: false },
            { tag: "offline", lines: 4, join: false }
        ]
    }

    function test_states(data) {
        const host = make(data.tag)
        verify(host.card.visible)
        const lines = [part(host, "nextMeetingHeadline"), part(host, "nextMeetingTitle"), part(host, "nextMeetingDetail"),
                       part(host, "nextMeetingOverlap"), part(host, "nextMeetingAge")].filter(line => line.visible)
        compare(lines.length, data.lines)
        for (const line of lines)
            verify(!line.truncated, line.text)
        compare(part(host, "nextMeetingJoin").visible, data.join)
        verify(part(host, "nextMeetingToday").visible)
        // Everything is inside the card.
        for (const line of lines)
            verify(line.mapToItem(host.card, 0, line.height).y <= host.card.height)
        verify(part(host, "nextMeetingButton").Accessible.name.startsWith(host.next.headline))
    }

    function test_hidden_takes_no_room() {
        const host = make("hidden")
        verify(!host.card.visible)
        compare(host.card.implicitHeight, 0)
    }

    function test_the_pointer() {
        const host = make("soon")
        mouseClick(part(host, "nextMeetingTitle"))
        compare(host.next.calls, ["open"])
        mouseClick(part(host, "nextMeetingToday"))
        mouseClick(part(host, "nextMeetingJoin"))
        compare(host.next.calls, ["open", "openToday", "join"])
    }

    function test_the_keyboard() {
        const host = make("soon")
        const button = part(host, "nextMeetingButton")
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(button.visualFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Tab)
        verify(part(host, "nextMeetingToday").activeFocus)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Tab)
        verify(part(host, "nextMeetingJoin").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(host.next, "calls", ["open", "openToday", "join"])
    }

    function test_long_words_and_a_narrow_pane() {
        const host = make("overlap")
        host.width = 150
        host.next.title = "ישיבת צוות שבועית על התקציב לשנה הבאה"
        host.next.overlap = "An event with a very long title indeed overlaps"
        waitForRendering(host)
        const title = part(host, "nextMeetingTitle")
        verify(title.truncated)
        compare(title.effectiveHorizontalAlignment, Text.AlignLeft)
        const headline = part(host, "nextMeetingHeadline")
        verify(headline.x + headline.width <= part(host, "nextMeetingToday").x)
        verify(part(host, "nextMeetingOverlap").truncated)
    }
}
