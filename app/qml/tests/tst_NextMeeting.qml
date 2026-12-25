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
            property alias reminder: reminder

            width: 240
            height: 200
            color: Theme.window

            Core.NextMeeting { id: next }
            Core.MeetingReminder {
                id: reminder

                next: next
            }
            NextMeetingCard {
                id: card

                width: parent.width
                nextMeeting: next
                reminder: reminder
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

    // §3.28: at its time the card is the reminder.
    function test_the_reminder() {
        const host = make("reminder")
        const buttons = part(host, "reminderButtons")
        verify(buttons.visible)
        verify(!part(host, "nextMeetingJoin").visible)
        compare(host.card.Accessible.name, "Reminder")
        compare(part(host, "nextMeetingHeadline").text, "Starts in 15 min")
        verify(buttons.mapToItem(host.card, 0, buttons.height).y <= host.card.height)
        host.next.calls = []
        part(host, "nextMeetingButton").forceActiveFocus(Qt.TabFocusReason)
        const snooze = part(host, "reminderSnooze")
        snooze.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const menu = part(host, "snoozeMenu")
        tryCompare(menu, "opened", true)
        compare(menu.width, Theme.snoozeReminderWidth)
        compare([0, 1, 2].map(at => part(menu.contentItem, "snooze" + at).text), ["5 minutes", "10 minutes", "When it starts"])
        compare(part(menu.contentItem, "snooze2").note, "10:00")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(host.reminder.calls, ["snooze 10"])
        tryCompare(buttons, "visible", false)
        verify(part(host, "nextMeetingJoin").visible)
        // The keyboard is not left on a button that has gone.
        tryCompare(part(host, "nextMeetingButton"), "activeFocus", true)
    }

    function test_the_reminder_of_a_meeting_in_a_room() {
        const host = make("reminder-room")
        verify(!part(host, "reminderJoin").visible)
        const done = part(host, "reminderDone")
        compare(done.Accessible.name, "Done")
        mouseClick(done)
        compare(host.reminder.calls, ["done"])
    }

    // As long as nothing can be done with a reminder, there are no buttons that do nothing.
    function test_without_reminders_the_card_is_the_meeting_s() {
        const host = make("reminder")
        host.card.reminder = null
        verify(!part(host, "reminderButtons").visible)
        verify(part(host, "nextMeetingJoin").visible)
        compare(part(host, "nextMeetingTitle").text, "Weekly stand-up")
        compare(host.card.Accessible.name, "Next meeting")
    }

    function test_joining_from_the_reminder() {
        const host = make("reminder")
        host.next.calls = []
        mouseClick(part(host, "reminderJoin"))
        compare(host.next.calls, ["join"])
    }

    // Each reminder is said once, by the card that is seen.
    function test_every_ringing_is_said_once() {
        const host = make("soon")
        const said = createTemporaryObject(spyComponent, testCase, { target: host.card, signalName: "said" })
        host.next.show("reminder")
        tryCompare(said, "count", 1)
        compare(said.signalArguments[0][0], "Starts in 15 min, Weekly stand-up, 10:00–10:15 · Online")
        // Its countdown goes on: nothing is said.
        host.next.headline = "Starts in 14 min"
        host.next.spokenName = "Starts in 14 min, Weekly stand-up"
        wait(0)
        compare(said.count, 1)
        // Another one in its place.
        host.next.show("reminder-room")
        tryCompare(said, "count", 2)
        // On a pane that isn't seen.
        host.card.visible = false
        host.next.show("reminder")
        wait(0)
        compare(said.count, 2)
    }

    Component {
        id: spyComponent

        SignalSpy {}
    }
}
