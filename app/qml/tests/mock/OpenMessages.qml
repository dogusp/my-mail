import QtQml.Models

// A stand-in for the core's `OpenMessages` (ARCHITECTURE §9.13) in the QML tests: a row for every message that
// has a window of its own.
ListModel {
    id: model

    property int windowWidth: 0
    property int windowHeight: 0

    signal raiseRequested(string windowId)

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function close(windowId: string) {
        record("close " + windowId)
        for (let row = 0; row < count; ++row) {
            if (get(row).windowId === windowId) {
                remove(row)
                return
            }
        }
    }
    function setActive(windowId: string, active: bool) {
        record("setActive " + windowId + " " + active)
    }
    function keepSize(width: int, height: int) {
        record("keepSize " + width + " " + height)
        windowWidth = width
        windowHeight = height
    }
}
