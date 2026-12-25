import QtQuick
import QtQuick.Layouts
import MyMail

// The end of the left pane, the same in mail and in the calendar (DESIGN §3.1): the next meeting over the switch between the places.
ColumnLayout {
    id: foot

    required property var commands
    required property var nextMeeting
    // The window shows the calendar, not mail.
    property bool calendar: false

    spacing: Theme.space2

    NextMeetingCard {
        objectName: "nextMeetingCard"
        Layout.fillWidth: true
        Layout.leftMargin: Theme.space2
        Layout.rightMargin: Theme.space2
        Layout.topMargin: Theme.space8 - Theme.space2
        Layout.bottomMargin: Theme.space8 - Theme.space2
        nextMeeting: foot.nextMeeting
        // `reminder` isn't connected yet: it waits for the core to snooze a reminder and to end it.
    }

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: Theme.borderWidth
        color: Theme.border
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.topMargin: Theme.space8 - Theme.space2
        Layout.leftMargin: Theme.space2
        Layout.rightMargin: Theme.space2
        spacing: Theme.space4

        SegmentButton {
            objectName: "showMail"
            iconName: "mail"
            text: "Mail"
            shortcut: foot.commands.keysOf("show-mail")
            current: !foot.calendar
            onClicked: foot.commands.run("show-mail")
        }

        SegmentButton {
            objectName: "showCalendar"
            iconName: "calendar"
            text: "Calendar"
            shortcut: foot.commands.keysOf("show-calendar")
            current: foot.calendar
            enabled: foot.commands.available.includes("show-calendar")
            onClicked: foot.commands.run("show-calendar")
        }

        Item {
            Layout.fillWidth: true
        }
    }
}
