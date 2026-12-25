import QtQuick
import MyMail

// An event in its own window (DESIGN §3.28): what it is at the left, the people and its settings at the right. It has an `EventDetails`
// of its own, and its questions are asked here, so nothing in it follows the calendar behind it.
CalendarWindow {
    id: window

    // Which window it is: only what is asked for in it is asked and chosen here.
    property string owner
    required property var details
    required property var question
    // The calendars it can go to, `CalendarTarget`: "Move to a calendar…".
    required property var target
    // Another time for somebody else's meeting, `MeetingProposal`.
    required property var meetingProposal

    readonly property alias page: shownPage
    // Its keys are off under a menu or a question.
    readonly property bool listens: !menu.engaged && !picker.engaged && !ask.engaged && !proposalPanel.engaged

    // my-mail quits: nothing is asked.
    function closeForQuit() {
        released = true
        close()
    }

    objectName: "eventWindow"
    title: details.title.length > 0 ? details.title : "Event"
    width: Theme.messageWindowWidth
    height: Theme.messageWindowHeight
    minimumWidth: Theme.messageWindowMinWidth
    minimumHeight: Theme.messageWindowMinHeight
    Component.onCompleted: shownPage.focusPage(Qt.OtherFocusReason)

    EventPage {
        id: shownPage

        anchors.fill: parent
        focus: true
        aside: true
        details: window.details
        onMenuRequested: (id, button, byKeyboard) => {
            window.details.openMenu(id)
            menu.name = id === "more" ? "More" : "Categories"
            menu.show(window.details.menu, button, null, byKeyboard, true)
        }
    }

    CalendarMenu {
        id: menu

        objectName: "eventWindowMenu"
        name: "More"
        onChosen: (id) => window.details.runMenu(id)
    }
    CalendarPicker {
        id: picker

        objectName: "eventWindowPicker"
        picker: window.target
        owner: window.owner
    }
    PickersProposal {
        id: proposalPanel

        objectName: "eventWindowProposal"
        proposal: window.meetingProposal
        owner: window.owner
    }
    // "Which ones do you want to change?" opens at the button that asked.
    CalendarAsk {
        id: ask

        question: window.question
        owner: window.owner
        anchorItem: shownPage.lastButton
    }

    Connections {
        target: window.details

        function onTargetRequested() {
            picker.show(shownPage.lastButton ?? shownPage, shownPage.lastByKeyboard)
        }
        // The user took the event away.
        function onFinished() {
            window.closeRequested()
        }
    }

    Connections {
        target: window.meetingProposal

        function onRequested() {
            if (window.meetingProposal.owner === window.owner)
                proposalPanel.show(shownPage.lastButton ?? shownPage, shownPage.lastByKeyboard, shownPage)
        }
    }

    Shortcut {
        sequence: Session.placeKey("calendar", "move-to-calendar")
        enabled: window.listens
        onActivated: window.details.moveToCalendar()
    }
    Shortcut {
        sequence: Session.placeKey("calendar", "delete")
        enabled: window.listens && window.details.foot.some(one => one.id === "delete")
        onActivated: window.details.act("delete")
    }
}
