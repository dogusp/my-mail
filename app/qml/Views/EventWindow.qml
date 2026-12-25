import QtQuick
import MyMail

// An event in its own window (DESIGN §3.28): what it is at the left, the people and its settings at the right. It has `EventDetails`
// and a question of its own, so nothing in it follows the calendar behind it.
//
// Nothing in the app opens it yet: it waits for the core's details of one event.
CalendarWindow {
    id: window

    required property var details
    required property var question
    // Whom to copy the answers, `CalendarTarget`: "Move to a calendar…".
    required property var target

    readonly property alias page: shownPage

    objectName: "eventWindow"
    title: details.title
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

        picker: window.target
    }
    // "Which ones do you want to change?" opens at the button that asked.
    CalendarAsk {
        question: window.question
        anchorItem: shownPage.lastButton
    }

    Connections {
        target: window.details

        function onTargetRequested() {
            picker.show(shownPage.lastButton ?? shownPage, shownPage.lastByKeyboard)
        }
    }

    Shortcut {
        sequence: "Ctrl+Shift+V"
        onActivated: window.details.moveToCalendar()
    }
}
