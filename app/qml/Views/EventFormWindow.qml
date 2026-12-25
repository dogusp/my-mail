import QtQuick
import MyMail

// The window of a new event, or of one that is changed (DESIGN §3.29). Closing it keeps what was written on this computer and asks
// nothing; the toast behind it says so.
//
// Nothing in the app opens it yet: it waits for the core's drafts of an event.
CalendarWindow {
    id: window

    // What `EventForm` needs, one object of the core for each part.
    required property var form
    required property var repeat
    required property var freeTimes
    required property var startDay
    required property var endDay
    required property var zones
    required property var people
    required property var optionalPeople
    required property var suggestions
    required property var files
    required property var words
    required property var question

    readonly property alias view: written

    function closeForQuit() {
        written.settle()
        released = true
        close()
    }

    objectName: "eventFormWindow"
    title: form.windowTitle
    closeText: "Close and keep it"
    width: Theme.eventFormWidth
    height: Theme.eventFormHeight
    minimumWidth: Theme.eventFormMinWidth
    minimumHeight: Theme.eventFormMinHeight
    onCloseRequested: {
        written.settle()
        form.close()
    }
    Component.onCompleted: written.focusStart()

    EventForm {
        id: written

        anchors.fill: parent
        focus: true
        form: window.form
        repeat: window.repeat
        freeTimes: window.freeTimes
        startDay: window.startDay
        endDay: window.endDay
        zones: window.zones
        people: window.people
        optionalPeople: window.optionalPeople
        suggestions: window.suggestions
        files: window.files
        words: window.words
    }
    CalendarAsk {
        question: window.question
        anchorItem: written
    }
}
