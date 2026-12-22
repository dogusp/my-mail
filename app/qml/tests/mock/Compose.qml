import QtQml.Models

// A stand-in for the core's `Compose` (ARCHITECTURE §9.7): a row for every draft that has a window of
// its own, and the one written in the reading pane.
ListModel {
    id: model

    property string inlineDraft

    // What `leave` answers, and what was asked.
    property bool empty: true
    property var calls: []

    signal raiseRequested(string draftId)
    signal left()

    function leave(): bool {
        calls = calls.concat(["leave"])
        return empty
    }
}
