import QtQml

// A stand-in for the core's `MessageSource` (ARCHITECTURE §9.6) in the QML tests.
QtObject {
    property string state
    property string text
    property string note
    property string problem

    property var calls: []

    function tryAgain() {
        calls = calls.concat(["tryAgain"])
        problem = ""
        state = "loading"
    }
    function close() {
        calls = calls.concat(["close"])
        text = ""
        note = ""
        problem = ""
        state = ""
    }
}
