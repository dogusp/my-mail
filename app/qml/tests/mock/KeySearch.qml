import QtQml

// A stand-in for the core's `KeySearch` (ARCHITECTURE §9.18) in the QML tests: looking for Paul's key.
QtObject {
    property string title
    property string message
    property string places
    property bool busy: false
    property string result
    property string resultNote
    property bool found: false
    property string lookText: "Look"
    property string fileProblem

    signal finished()

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open(address: string, name: string) {
        record("open " + address)
        title = "Find a key for " + name
        message = "Asking tells these places that you are looking for " + address + "."
        places = "example.com, and keys.openpgp.org"
        result = resultNote = fileProblem = ""
        found = busy = false
        lookText = "Look"
    }
    function close() {
        record("close")
    }
    function look() {
        record("look")
        busy = true
    }
    function useFound() {
        record("useFound")
        finished()
    }
    function chooseFile() {
        record("chooseFile")
    }
}
