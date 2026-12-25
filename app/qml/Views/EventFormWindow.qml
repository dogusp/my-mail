import QtQuick
import MyMail

// The window of a new event, or of one that is changed (DESIGN §3.29). Closing it keeps what was written on this computer and asks
// nothing; the toast behind it says so.
CalendarWindow {
    id: window

    // What `EventForm` needs.
    required property EventFormParts parts
    // The core's `CalendarQuestion`, and whose questions of it are asked here: the form's number.
    required property var question
    required property string owner

    readonly property alias view: written

    function closeForQuit() {
        written.settle()
        released = true
        close()
    }

    objectName: "eventFormWindow"
    title: parts.form.windowTitle
    closeText: "Close and keep the draft"
    width: Theme.eventFormWidth
    height: Theme.eventFormHeight
    minimumWidth: Theme.eventFormMinWidth
    minimumHeight: Theme.eventFormMinHeight
    onCloseRequested: {
        written.settle()
        parts.form.close()
    }
    Component.onCompleted: written.focusStart()

    EventForm {
        id: written

        anchors.fill: parent
        focus: true
        form: window.parts.form
        repeat: window.parts.repeat
        startDay: window.parts.startDay
        endDay: window.parts.endDay
        untilDay: window.parts.untilDay
        zones: window.parts.zones
        people: window.parts.people
        optionalPeople: window.parts.optionalPeople
        words: window.parts.words
        suggestions: window.parts.suggestions
        files: window.parts.files
        freeTimes: window.parts.freeTimes
    }
    CalendarAsk {
        question: window.question
        owner: window.owner
        anchorItem: written
    }
}
