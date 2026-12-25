import QtQuick
import QtQuick.Layouts
import MyMail

// The end of the left pane, the same in mail, in the calendar and in the contacts (DESIGN §3.1, §3.37): the next meeting over the switch
// between the places. With three of them the one where one is has its word, the others only their sign.
ColumnLayout {
    id: foot

    required property var commands
    required property var nextMeeting
    // What can be done with a reminder on the card.
    property var meetingReminder: null
    // The window shows the calendar, not mail.
    property bool calendar: false
    // Or the contacts.
    property bool contacts: false
    // There are contacts as soon as there is a command that shows them.
    readonly property bool three: commands.keysOf("show-contacts").length > 0

    spacing: Theme.space2

    NextMeetingCard {
        objectName: "nextMeetingCard"
        Layout.fillWidth: true
        Layout.leftMargin: Theme.space2
        Layout.rightMargin: Theme.space2
        Layout.topMargin: Theme.space8 - Theme.space2
        Layout.bottomMargin: Theme.space8 - Theme.space2
        nextMeeting: foot.nextMeeting
        reminder: foot.meetingReminder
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
            current: !foot.calendar && !foot.contacts
            signOnly: foot.three && !current
            onClicked: foot.commands.run("show-mail")
        }

        SegmentButton {
            objectName: "showCalendar"
            iconName: "calendar"
            text: "Calendar"
            shortcut: foot.commands.keysOf("show-calendar")
            current: foot.calendar
            signOnly: foot.three && !current
            enabled: foot.commands.available.includes("show-calendar")
            onClicked: foot.commands.run("show-calendar")
        }

        SegmentButton {
            objectName: "showContacts"
            visible: foot.three
            iconName: "people"
            text: "Contacts"
            shortcut: foot.commands.keysOf("show-contacts")
            current: foot.contacts
            signOnly: !current
            enabled: foot.commands.available.includes("show-contacts")
            onClicked: foot.commands.run("show-contacts")
        }

        Item {
            Layout.fillWidth: true
        }
    }
}
