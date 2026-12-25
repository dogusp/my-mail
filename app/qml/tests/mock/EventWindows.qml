import QtQml.Models

// A stand-in for the core's `EventWindows` (ARCHITECTURE §9.14) in the QML tests: a row for every event that is open in a window of its own.
ListModel {
    id: model

    property var calls: []

    signal raiseRequested(string windowId)

    function close(windowId: string) {
        calls = calls.concat(["close " + windowId])
        for (let row = 0; row < count; ++row) {
            if (get(row).windowId === windowId) {
                remove(row)
                return
            }
        }
    }
}
